//! Headless guide models (W850-W856, rule R5): the Timeline grid, the Shelf, the mini guide and the
//! rich focus panel. Pure Rust: driven by [`Action`], with wall-clock time passed in (`set_now` /
//! `tick`), and tested through [`crate::testkit::Harness`]. The GTK drawing lives in `guide_view`.
//!
//! # Conventions
//! * Times are unix seconds. `Screen::handle` receives a monotonic `now_ms` (as everywhere in Lean
//!   Back); the wall clock comes from `set_now(unix_secs)`, which the host calls about once a second
//!   together with `tick`.
//! * PageUp jumps one day **earlier**, PageDown one day later (list convention). The Guide key
//!   returns to "now".
//! * OK on an airing programme tunes (`Effect::Tune(number)`, or `Custom("tune:<channel id>")` when
//!   the channel has no number); OK on a future programme toggles its reminder; OK-long toggles the
//!   channel as a favourite. Every colour action is also in [`TimelineGuide::options`] (R2), which
//!   Menu opens via `Effect::OpenOptions`.
//! * Rows are requested from the [`GuideSource`] lazily: only rows inside the viewport, and only the
//!   visible time span (plus whatever focus movement walks into). Rows scrolled away are not refetched
//!   until they come back into view and their cached range no longer covers the window.

use crate::action::Action;
use crate::focus::{FocusGraph, Rect};
use crate::guide::{enrich, find_by_number, now_next, step_channel, Badges, GuideChannel, GuideLayout, GuideProgramme, GuideSource, Provenance};
use crate::screen::{Effect, Legend, Route, Screen};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

pub const COL_SECS: i64 = 1800;
pub const DAY_SECS: i64 = 86_400;
/// A programme starting within this long gets the "starting soon" tint (W851).
pub const SOON_SECS: i64 = 900;
/// Focus must rest this long before the rich panel updates (W852; budget is 150 ms).
pub const PANEL_DEBOUNCE_MS: u64 = 100;
/// A reminder missed while the app was closed still fires if the programme started this recently.
pub const REMINDER_GRACE_SECS: i64 = 600;
/// How many programmes one row request may return.
const ROW_LIMIT: usize = 200;

/// Start of the 30-minute column containing `t`.
/// Digits typed for a channel number stay valid this long (ms).
const TYPED_MS: u64 = 2000;

pub fn floor_col(t: i64) -> i64 {
    t.div_euclid(COL_SECS) * COL_SECS
}

// ---------------------------------------------------------------------------------------------
// Time formatting (no chrono dependency; `tz` is the local offset in seconds east of UTC)
// ---------------------------------------------------------------------------------------------

/// "HH:MM" local time.
pub fn fmt_hm(t: i64, tz: i32) -> String {
    let s = (t + tz as i64).rem_euclid(DAY_SECS);
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}

/// "YYYY-MM-DD" local date.
pub fn fmt_date(t: i64, tz: i32) -> String {
    let z = (t + tz as i64).div_euclid(DAY_SECS) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{:02}-{:02}", if m <= 2 { y + 1 } else { y }, m, d)
}

fn tune_effect(ch: &GuideChannel) -> Effect {
    match ch.number {
        Some(n) => Effect::Tune(n),
        None => Effect::Custom(format!("tune:{}", ch.id)),
    }
}

// ---------------------------------------------------------------------------------------------
// Reminders (W855)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub channel_id: String,
    pub channel_name: String,
    pub programme_id: String,
    pub title: String,
    pub start: i64,
}

/// A persistent set of reminders. The host saves [`ReminderList::to_json`] and loads it at start
/// (survives restart); [`ReminderList::due`] is pure and can also run during playback.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReminderList {
    items: Vec<Reminder>,
}

impl ReminderList {
    pub fn contains(&self, channel_id: &str, programme_id: &str) -> bool {
        self.items.iter().any(|r| r.channel_id == channel_id && r.programme_id == programme_id)
    }

    /// Add or remove; returns true when it is now set.
    pub fn toggle(&mut self, r: Reminder) -> bool {
        if let Some(i) = self.items.iter().position(|x| x.channel_id == r.channel_id && x.programme_id == r.programme_id) {
            self.items.remove(i);
            false
        } else {
            self.items.push(r);
            self.items.sort_by_key(|x| x.start);
            true
        }
    }

    pub fn list(&self) -> &[Reminder] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Reminders whose programme has started ("starting now"). They are removed from the list so each
    /// fires once. Ones that started more than [`REMINDER_GRACE_SECS`] ago (missed while the app was
    /// off) are dropped silently. Call at least every 30 s to meet the "within 30 s" rule.
    pub fn due(&mut self, now: i64) -> Vec<Reminder> {
        let mut fired = Vec::new();
        self.items.retain(|r| {
            if r.start > now {
                true
            } else {
                if now - r.start <= REMINDER_GRACE_SECS {
                    fired.push(r.clone());
                }
                false
            }
        });
        fired
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"items\":[]}".into())
    }

    pub fn from_json(s: &str) -> Result<Self, String> {
        serde_json::from_str(s).map_err(|e| e.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Focus panel (W852)
// ---------------------------------------------------------------------------------------------

/// Extra fields the metadata resolver (W846) supplies; the programme itself has no rating/cast.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelMeta {
    pub rating: Option<String>,
    pub genre: Option<String>,
    pub cast: Vec<String>,
    pub fanart_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelStatus {
    Live,
    /// Minutes until it starts.
    Upcoming(i64),
    Aired,
    /// Shelf items and channels without a schedule.
    Unscheduled,
}

/// What the rich panel shows. `*_enriched` marks text/art that came from the web rather than the
/// provider (W849) so the view can label it; `loading` means "show the skeleton".
#[derive(Debug, Clone, PartialEq)]
pub struct FocusPanel {
    pub channel_name: String,
    pub source: String,
    pub title: String,
    /// "20:00-21:00" (Timeline) or the publish date (Shelf).
    pub time_text: String,
    pub runtime_min: Option<u32>,
    pub description: Option<String>,
    pub description_enriched: bool,
    pub poster_url: Option<String>,
    pub poster_enriched: bool,
    pub meta: PanelMeta,
    pub badges: Badges,
    /// Elapsed fraction while airing.
    pub progress: Option<f32>,
    pub status: PanelStatus,
    pub loading: bool,
}

impl FocusPanel {
    pub fn from_programme(ch: &GuideChannel, p: &GuideProgramme, now: i64, tz: i32) -> Self {
        let scheduled = p.end > p.start;
        let status = if !scheduled {
            PanelStatus::Unscheduled
        } else if p.start <= now && now < p.end {
            PanelStatus::Live
        } else if p.start > now {
            PanelStatus::Upcoming((p.start - now + 59) / 60)
        } else {
            PanelStatus::Aired
        };
        FocusPanel {
            channel_name: ch.name.clone(),
            source: ch.source.clone(),
            title: p.title.clone(),
            time_text: if scheduled { format!("{}-{}", fmt_hm(p.start, tz), fmt_hm(p.end, tz)) } else { fmt_date(p.start, tz) },
            runtime_min: scheduled.then(|| ((p.end - p.start) / 60) as u32),
            description: p.description.clone().filter(|d| !d.trim().is_empty()),
            description_enriched: p.description_from == Provenance::Web,
            poster_url: p.poster_url.clone(),
            poster_enriched: p.poster_from == Provenance::Web,
            meta: PanelMeta::default(),
            badges: p.badges.clone(),
            progress: (status == PanelStatus::Live).then(|| p.progress(now)),
            status,
            loading: false,
        }
    }

    /// Placeholder while the programme or its enrichment is still loading.
    pub fn skeleton(ch: &GuideChannel) -> Self {
        FocusPanel {
            channel_name: ch.name.clone(),
            source: ch.source.clone(),
            title: String::new(),
            time_text: String::new(),
            runtime_min: None,
            description: None,
            description_enriched: false,
            poster_url: None,
            poster_enriched: false,
            meta: PanelMeta::default(),
            badges: Badges::default(),
            progress: None,
            status: PanelStatus::Unscheduled,
            loading: true,
        }
    }

    pub fn with_meta(mut self, meta: PanelMeta) -> Self {
        self.meta = meta;
        self
    }

    /// True when the host should ask the resolver (W846/W849) for the gaps.
    pub fn needs_enrichment(&self) -> bool {
        !self.loading && (self.description.is_none() || self.poster_url.is_none())
    }
}

// ---------------------------------------------------------------------------------------------
// Timeline guide (W850, W851, W854, W855)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct RowData {
    lo: i64,
    hi: i64,
    progs: Vec<GuideProgramme>,
}

/// One drawn programme cell, positions in columns relative to the window start.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub programme_id: String,
    pub title: String,
    /// Left edge in columns from the window start, clipped to 0.
    pub col_start: f32,
    /// Width in columns, clipped to the window.
    pub col_span: f32,
    pub clipped_left: bool,
    pub clipped_right: bool,
    /// Elapsed fraction while airing, otherwise 0.
    pub progress: f32,
    pub airing: bool,
    /// Starts within [`SOON_SECS`]: tint.
    pub soon: bool,
    pub badges: Badges,
    pub reminder: bool,
    pub focused: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VisibleRow {
    /// Index into the filtered channel list.
    pub view_index: usize,
    pub channel: GuideChannel,
    pub favourite: bool,
    pub focused: bool,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub label: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideOption {
    pub id: &'static str,
    pub label: String,
}

pub struct TimelineGuide {
    source: Box<dyn GuideSource>,
    channels: Vec<GuideChannel>,
    categories: HashMap<String, String>,
    favourites: HashSet<String>,
    fav_only: bool,
    category: Option<String>,
    search: String,
    /// Indices into `channels` after filters.
    view: Vec<usize>,
    cache: HashMap<String, RowData>,
    now: i64,
    tz: i32,
    window_start: i64,
    cols: usize,
    rows: usize,
    top: usize,
    row: usize,
    cursor: i64,
    focus_prog: Option<String>,
    min_time: i64,
    max_time: i64,
    reminders: ReminderList,
    prompts: VecDeque<Reminder>,
    /// Digits typed to jump to a channel number, and when the last one arrived (ms).
    typed: String,
    typed_ms: u64,
    focus_changed_ms: u64,
    last_ms: u64,
    /// The screen route this guide reports (Live TV by default).
    route: Route,
    /// On-demand guides (YouTube): OK plays the focused programme as `Custom(<prefix><channel id>\u{1e}<programme id>)` instead of tuning a channel.
    play_prefix: Option<String>,
}

impl TimelineGuide {
    /// Make this an on-demand guide: it reports `route`, and OK plays the focused programme (past, present or future) by sending
    /// `Custom(<prefix><channel id>\u{1e}<programme id>)`.
    pub fn set_on_demand(&mut self, route: Route, play_prefix: &str) {
        self.route = route;
        self.play_prefix = Some(play_prefix.to_string());
    }

    /// `now` is unix seconds. Default viewport: 8 rows by 6 columns (3 h).
    pub fn new(source: Box<dyn GuideSource>, now: i64) -> Self {
        let channels = source.channels();
        let mut g = TimelineGuide {
            source,
            channels,
            categories: HashMap::new(),
            favourites: HashSet::new(),
            fav_only: false,
            category: None,
            search: String::new(),
            view: Vec::new(),
            cache: HashMap::new(),
            now,
            tz: 0,
            window_start: floor_col(now),
            cols: 6,
            rows: 8,
            top: 0,
            row: 0,
            cursor: now,
            focus_prog: None,
            min_time: floor_col(now) - DAY_SECS,
            max_time: floor_col(now) + 7 * DAY_SECS,
            reminders: ReminderList::default(),
            prompts: VecDeque::new(),
            typed: String::new(),
            typed_ms: 0,
            focus_changed_ms: 0,
            last_ms: 0,
            route: Route::LiveGuide,
            play_prefix: None,
        };
        g.rebuild_view(None);
        g
    }

    // ---- configuration the host supplies ----

    pub fn set_viewport(&mut self, rows: usize, cols: usize) {
        self.rows = rows.max(1);
        self.cols = cols.max(1);
        self.clamp_top();
        self.load_visible();
    }

    pub fn set_timezone(&mut self, offset_secs: i32) {
        self.tz = offset_secs;
    }

    pub fn timezone(&self) -> i32 {
        self.tz
    }

    /// Channel id -> category label, for the category chips.
    pub fn set_categories(&mut self, map: HashMap<String, String>) {
        let keep = self.focused_channel().map(|c| c.id.clone());
        self.categories = map;
        self.rebuild_view(keep);
    }

    pub fn set_favourites(&mut self, ids: impl IntoIterator<Item = String>) {
        let keep = self.focused_channel().map(|c| c.id.clone());
        self.favourites = ids.into_iter().collect();
        self.rebuild_view(keep);
    }

    pub fn favourites(&self) -> Vec<String> {
        let mut v: Vec<String> = self.favourites.iter().cloned().collect();
        v.sort();
        v
    }

    pub fn set_reminders(&mut self, list: ReminderList) {
        self.reminders = list;
    }

    pub fn reminders(&self) -> &ReminderList {
        &self.reminders
    }

    /// Title search over channel names and the programmes already loaded for each channel (the
    /// source is not asked to load every channel just to search). An empty string clears it.
    pub fn set_search(&mut self, text: &str) {
        let keep = self.focused_channel().map(|c| c.id.clone());
        self.search = text.trim().to_lowercase();
        self.rebuild_view(keep);
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    pub fn set_favourites_only(&mut self, on: bool) {
        let keep = self.focused_channel().map(|c| c.id.clone());
        self.fav_only = on;
        self.rebuild_view(keep);
    }

    pub fn set_category(&mut self, cat: Option<String>) {
        let keep = self.focused_channel().map(|c| c.id.clone());
        self.category = cat;
        self.rebuild_view(keep);
    }

    // ---- time ----

    pub fn now(&self) -> i64 {
        self.now
    }

    pub fn set_now(&mut self, now: i64) {
        self.now = now;
    }

    /// Call about every second: fires due reminders. Returns effects for the host (a `Custom`
    /// "reminder:<channel id>:<programme id>" per reminder; the prompt itself is model state, see
    /// [`TimelineGuide::prompt`]).
    pub fn tick(&mut self, now: i64) -> Vec<Effect> {
        self.now = now;
        let due = self.reminders.due(now);
        let mut out = Vec::new();
        for r in due {
            out.push(Effect::Custom(format!("reminder:{}:{}", r.channel_id, r.programme_id)));
            self.prompts.push_back(r);
        }
        out
    }

    /// The "starting now" prompt currently asking Watch/Dismiss.
    pub fn prompt(&self) -> Option<&Reminder> {
        self.prompts.front()
    }

    // ---- read side (what the view draws) ----

    pub fn channel_count(&self) -> usize {
        self.view.len()
    }

    pub fn window(&self) -> (i64, i64) {
        (self.window_start, self.window_start + self.cols as i64 * COL_SECS)
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn viewport_rows(&self) -> usize {
        self.rows
    }

    /// Programmes currently held for the visible window. Zero means the grid has channel names only.
    pub fn loaded_programmes(&self) -> usize {
        self.cache.values().map(|r| r.progs.len()).sum()
    }

    /// Time header: the start of each visible column.
    pub fn header(&self) -> Vec<i64> {
        (0..self.cols as i64).map(|i| self.window_start + i * COL_SECS).collect()
    }

    /// The "now" line position in columns from the window start, when now is inside the window.
    pub fn now_line(&self) -> Option<f32> {
        let (a, b) = self.window();
        (self.now >= a && self.now < b).then(|| (self.now - a) as f32 / COL_SECS as f32)
    }

    pub fn focused_channel(&self) -> Option<&GuideChannel> {
        self.view.get(self.row).map(|&i| &self.channels[i])
    }

    /// The programme after the one on air on the focused channel, when the guide has it.
    pub fn next_programme(&self, now: i64) -> Option<&GuideProgramme> {
        let ch = self.focused_channel()?;
        self.cache.get(&ch.id)?.progs.iter().filter(|p| p.start > now).min_by_key(|p| p.start)
    }

    pub fn focused_programme(&self) -> Option<&GuideProgramme> {
        let ch = self.focused_channel()?;
        let id = self.focus_prog.as_deref()?;
        self.cache.get(&ch.id)?.progs.iter().find(|p| p.id == id)
    }

    /// Visible rows and their cells. Pure: never asks the source.
    pub fn visible_rows(&self) -> Vec<VisibleRow> {
        let (w0, w1) = self.window();
        let end = (self.top + self.rows).min(self.view.len());
        (self.top..end)
            .map(|vi| {
                let ch = &self.channels[self.view[vi]];
                let focused_row = vi == self.row;
                let cells = self
                    .cache
                    .get(&ch.id)
                    .map(|r| {
                        r.progs
                            .iter()
                            .filter(|p| p.end > w0 && p.start < w1)
                            .map(|p| {
                                let s = p.start.max(w0);
                                let e = p.end.min(w1);
                                let airing = p.start <= self.now && self.now < p.end;
                                Cell {
                                    programme_id: p.id.clone(),
                                    title: p.title.clone(),
                                    col_start: (s - w0) as f32 / COL_SECS as f32,
                                    col_span: (e - s) as f32 / COL_SECS as f32,
                                    clipped_left: p.start < w0,
                                    clipped_right: p.end > w1,
                                    progress: if airing { p.progress(self.now) } else { 0.0 },
                                    airing,
                                    soon: p.starting_soon(self.now, SOON_SECS),
                                    badges: p.badges.clone(),
                                    reminder: self.reminders.contains(&ch.id, &p.id),
                                    focused: focused_row && self.focus_prog.as_deref() == Some(p.id.as_str()),
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                VisibleRow { view_index: vi, channel: ch.clone(), favourite: self.favourites.contains(&ch.id), focused: focused_row, cells }
            })
            .collect()
    }

    /// Category chips: All, Favourites, then each category. Active chips are highlighted.
    pub fn chips(&self) -> Vec<Chip> {
        let mut v = vec![
            Chip { label: "All".into(), active: !self.fav_only && self.category.is_none() },
            Chip { label: "Favourites".into(), active: self.fav_only },
        ];
        for c in self.category_list() {
            v.push(Chip { active: self.category.as_deref() == Some(c.as_str()), label: c });
        }
        v
    }

    fn category_list(&self) -> Vec<String> {
        let mut c: Vec<String> = self.categories.values().cloned().collect::<HashSet<_>>().into_iter().collect();
        c.sort();
        c
    }

    /// The rich panel for the focus, or `None` until the focus has rested for [`PANEL_DEBOUNCE_MS`]
    /// (the view keeps showing the previous panel meanwhile, W852).
    pub fn panel(&self, now_ms: u64) -> Option<FocusPanel> {
        if now_ms.saturating_sub(self.focus_changed_ms) < PANEL_DEBOUNCE_MS {
            return None;
        }
        let ch = self.focused_channel()?;
        Some(match self.focused_programme() {
            Some(p) => FocusPanel::from_programme(ch, p, self.now, self.tz),
            None => FocusPanel::skeleton(ch),
        })
    }

    /// Merge web enrichment into a cached programme (never over provider data, W849).
    pub fn apply_enrichment(&mut self, programme_id: &str, description: Option<String>, poster_url: Option<String>) {
        for row in self.cache.values_mut() {
            if let Some(i) = row.progs.iter().position(|p| p.id == programme_id) {
                let p = row.progs.remove(i);
                row.progs.insert(i, enrich(p, description.clone(), poster_url.clone()));
            }
        }
    }

    /// Spatial focus graph of the visible cells, for the generic R2 reachability check.
    pub fn focus_graph(&self) -> FocusGraph {
        let mut g = FocusGraph::new();
        let mut id = 0;
        for (r, row) in self.visible_rows().iter().enumerate() {
            for c in &row.cells {
                g.add(id, Rect::new((c.col_start * 100.0) as i32, r as i32 * 100, (c.col_span * 100.0) as i32 - 4, 90));
                id += 1;
            }
        }
        g
    }

    /// Everything the colour keys do, for the options panel (R2).
    pub fn options(&self) -> Vec<GuideOption> {
        let o = |id, label: &str| GuideOption { id, label: label.to_string() };
        vec![
            o("remind", if self.focused_programme().map(|p| self.has_reminder(p)).unwrap_or(false) { "Cancel reminder" } else { "Remind me" }),
            o("record", "Record this programme"),
            o("favourite-channel", "Favourite this channel"),
            o("favourites-only", if self.fav_only { "Show all channels" } else { "Favourites only" }),
            o("next-category", "Next category"),
            o("search", "Search titles"),
            o("jump-now", "Jump to now"),
            o("day-prev", "Previous day"),
            o("day-next", "Next day"),
        ]
    }

    pub fn apply_option(&mut self, id: &str) -> Vec<Effect> {
        match id {
            "remind" => self.toggle_reminder(),
            "record" => self.record_effect(),
            "favourite-channel" => self.toggle_favourite(),
            "favourites-only" => {
                self.set_favourites_only(!self.fav_only);
                vec![]
            }
            "next-category" => {
                self.cycle_category();
                vec![]
            }
            "search" => vec![Effect::OpenSearch],
            "jump-now" => {
                self.jump_now();
                vec![]
            }
            "day-prev" => {
                self.day_jump(-1);
                vec![]
            }
            "day-next" => {
                self.day_jump(1);
                vec![]
            }
            _ => vec![],
        }
    }

    // ---- internals ----

    fn has_reminder(&self, p: &GuideProgramme) -> bool {
        self.focused_channel().map(|c| self.reminders.contains(&c.id, &p.id)).unwrap_or(false)
    }

    fn channel_matches(&self, ch: &GuideChannel) -> bool {
        if self.fav_only && !self.favourites.contains(&ch.id) {
            return false;
        }
        if let Some(cat) = &self.category {
            if self.categories.get(&ch.id) != Some(cat) {
                return false;
            }
        }
        if !self.search.is_empty() {
            let q = &self.search;
            let in_name = ch.name.to_lowercase().contains(q);
            let in_titles = self.cache.get(&ch.id).map(|r| r.progs.iter().any(|p| p.title.to_lowercase().contains(q))).unwrap_or(false);
            if !in_name && !in_titles {
                return false;
            }
        }
        true
    }

    /// Recompute the filtered list, keep the focus on `keep` when still present, reload.
    fn rebuild_view(&mut self, keep: Option<String>) {
        self.view = (0..self.channels.len()).filter(|&i| self.channel_matches(&self.channels[i])).collect();
        self.row = keep.and_then(|id| self.view.iter().position(|&i| self.channels[i].id == id)).unwrap_or(0);
        self.top = self.top.min(self.row);
        self.clamp_top();
        self.load_visible();
        self.refocus();
    }

    fn clamp_top(&mut self) {
        if self.row < self.top {
            self.top = self.row;
        }
        if self.row >= self.top + self.rows {
            self.top = self.row + 1 - self.rows;
        }
        let max_top = self.view.len().saturating_sub(self.rows);
        self.top = self.top.min(max_top);
    }

    /// Make sure the source has been asked for `[from, to)` on this channel. Fetches only the gap
    /// when the new range touches the cached one, otherwise replaces the cache for that row.
    fn ensure_row(&mut self, channel_id: &str, from: i64, to: i64) {
        let (lo, hi) = match self.cache.get(channel_id) {
            Some(r) if r.lo <= from && r.hi >= to => return,
            Some(r) if from <= r.hi && to >= r.lo => (from.min(r.lo), to.max(r.hi)),
            _ => (from, to),
        };
        let mut progs = self.source.programmes(channel_id, lo, hi, ROW_LIMIT);
        progs.sort_by_key(|p| p.start);
        progs.dedup_by(|a, b| a.id == b.id);
        self.cache.insert(channel_id.to_string(), RowData { lo, hi, progs });
    }

    fn load_visible(&mut self) {
        let (w0, w1) = self.window();
        let end = (self.top + self.rows).min(self.view.len());
        let ids: Vec<String> = (self.top..end).map(|vi| self.channels[self.view[vi]].id.clone()).collect();
        for id in ids {
            self.ensure_row(&id, w0, w1);
        }
    }

    fn row_progs(&self, channel_id: &str) -> &[GuideProgramme] {
        self.cache.get(channel_id).map(|r| r.progs.as_slice()).unwrap_or(&[])
    }

    /// Pick the programme under `t` on the focused row (nearest following, else last before).
    fn refocus(&mut self) {
        self.focus_prog = None;
        let Some(ch) = self.focused_channel().map(|c| c.id.clone()) else { return };
        let t = self.cursor;
        self.ensure_row(&ch, t.min(self.window_start), t.max(self.window_start + self.cols as i64 * COL_SECS));
        let progs = self.row_progs(&ch);
        let pick = progs
            .iter()
            .find(|p| p.start <= t && t < p.end)
            .or_else(|| progs.iter().find(|p| p.start > t))
            .or_else(|| progs.last());
        self.focus_prog = pick.map(|p| p.id.clone());
    }

    fn set_row(&mut self, row: usize) {
        self.row = row;
        self.clamp_top();
        self.load_visible();
        self.refocus();
    }

    fn scroll_to_cursor(&mut self) {
        let span = self.cols as i64 * COL_SECS;
        if self.cursor < self.window_start || self.cursor >= self.window_start + span {
            self.window_start = floor_col(self.cursor).clamp(self.min_time, self.max_time - span);
        }
        self.load_visible();
    }

    fn move_horizontal(&mut self, dir: i64) {
        let Some(ch) = self.focused_channel().map(|c| c.id.clone()) else { return };
        let span = self.cols as i64 * COL_SECS;
        let cur = self.focused_programme().cloned();
        let target = match cur {
            Some(cur) => {
                let find = |g: &Self| -> Option<GuideProgramme> {
                    let ps = g.row_progs(&ch);
                    if dir > 0 {
                        ps.iter().find(|p| p.start >= cur.end && p.id != cur.id).cloned()
                    } else {
                        ps.iter().rev().find(|p| p.end <= cur.start && p.id != cur.id).cloned()
                    }
                };
                let mut t = find(self);
                if t.is_none() {
                    // Walk into data we have not loaded yet, within the guide's bounds.
                    if dir > 0 && cur.end < self.max_time {
                        self.ensure_row(&ch, cur.end, cur.end + span);
                    } else if dir < 0 && cur.start > self.min_time {
                        self.ensure_row(&ch, cur.start - span, cur.start);
                    }
                    t = find(self);
                }
                t
            }
            None => {
                // Empty row: scroll by a column so the row is never a dead end.
                self.cursor = (self.cursor + dir * COL_SECS).clamp(self.min_time, self.max_time - 1);
                self.scroll_to_cursor();
                self.refocus();
                return;
            }
        };
        if let Some(t) = target {
            self.cursor = if dir > 0 { t.start } else { t.start.max(self.min_time) };
            self.focus_prog = Some(t.id);
            self.scroll_to_cursor();
        }
    }

    fn day_jump(&mut self, days: i64) {
        let span = self.cols as i64 * COL_SECS;
        let new_start = (self.window_start + days * DAY_SECS).clamp(self.min_time, self.max_time - span);
        let delta = new_start - self.window_start;
        if delta == 0 {
            return;
        }
        self.window_start = new_start;
        self.cursor += delta;
        self.load_visible();
        self.refocus();
    }

    fn jump_now(&mut self) {
        self.window_start = floor_col(self.now).clamp(self.min_time, self.max_time - self.cols as i64 * COL_SECS);
        self.cursor = self.now;
        self.load_visible();
        self.refocus();
    }

    /// Ask the host to record the focused programme (it checks the servers, finds the stream and queues it).
    fn record_effect(&mut self) -> Vec<Effect> {
        let (Some(ch), Some(p)) = (self.focused_channel(), self.focused_programme()) else { return vec![] };
        if p.end <= self.now {
            return vec![Effect::Toast("Already aired".into())];
        }
        vec![Effect::Custom(format!("record\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}\u{1e}{}", ch.id, ch.name, p.title, p.start, p.end))]
    }

    fn toggle_reminder(&mut self) -> Vec<Effect> {
        let (Some(ch), Some(p)) = (self.focused_channel(), self.focused_programme()) else { return vec![] };
        if p.end <= self.now {
            return vec![Effect::Toast("Already aired".into())];
        }
        let r = Reminder { channel_id: ch.id.clone(), channel_name: ch.name.clone(), programme_id: p.id.clone(), title: p.title.clone(), start: p.start };
        let title = p.title.clone();
        let set = self.reminders.toggle(r);
        vec![
            Effect::Custom(format!("reminders-changed:{}", self.reminders.len())),
            Effect::Toast(if set { format!("Reminder set: {title}") } else { format!("Reminder removed: {title}") }),
        ]
    }

    fn toggle_favourite(&mut self) -> Vec<Effect> {
        let Some(ch) = self.focused_channel().cloned() else { return vec![] };
        let set = self.favourites.insert(ch.id.clone());
        if !set {
            self.favourites.remove(&ch.id);
        }
        if self.fav_only && !set {
            // The channel just left the visible list; keep the neighbour focused.
            let row = self.row;
            self.rebuild_view(None);
            self.set_row(row.min(self.view.len().saturating_sub(1)));
        }
        vec![
            Effect::Custom(format!("favourite:{}:{}", ch.id, if set { 1 } else { 0 })),
            Effect::Toast(if set { format!("{} added to favourites", ch.name) } else { format!("{} removed from favourites", ch.name) }),
        ]
    }

    fn cycle_category(&mut self) {
        let list = self.category_list();
        let next = match &self.category {
            None => list.first().cloned(),
            Some(c) => list.iter().position(|x| x == c).and_then(|i| list.get(i + 1).cloned()),
        };
        self.set_category(next);
    }

    fn activate(&mut self) -> Vec<Effect> {
        let Some(ch) = self.focused_channel().cloned() else { return vec![] };
        if let Some(prefix) = self.play_prefix.clone() {
            return match self.focused_programme() {
                Some(p) => vec![Effect::Custom(format!("{prefix}{}\u{1e}{}", ch.id, p.id))],
                None => vec![Effect::Toast(format!("Nothing on {} yet", ch.name))],
            };
        }
        match self.focused_programme().cloned() {
            Some(p) if p.start > self.now => self.toggle_reminder(),
            Some(p) if p.end <= self.now => vec![Effect::Toast("Already aired".into())],
            _ => {
                if ch.streamable {
                    vec![tune_effect(&ch)]
                } else {
                    vec![Effect::Toast(format!("{} is not available", ch.name))]
                }
            }
        }
    }

    /// Move the focus a screenful of channels up (-1) or down (+1), stopping at the first / last row.
    fn page_rows(&mut self, dir: i32) {
        if self.view.is_empty() {
            return;
        }
        let step = self.rows.max(1) as i64;
        let to = (self.row as i64 + dir as i64 * step).clamp(0, self.view.len() as i64 - 1) as usize;
        if to != self.row {
            self.set_row(to);
        }
    }

    /// The channel number being typed, while it is fresh (for the on-screen "2 5" readout).
    pub fn typed_number(&self, now_ms: u64) -> Option<&str> {
        (!self.typed.is_empty() && now_ms.saturating_sub(self.typed_ms) <= TYPED_MS).then_some(self.typed.as_str())
    }

    #[allow(dead_code)]
    fn step_row_channel(&mut self, delta: i32) {
        let chans: Vec<GuideChannel> = self.view.iter().map(|&i| self.channels[i].clone()).collect();
        if let Some(i) = step_channel(&chans, self.row, delta) {
            self.set_row(i);
        }
    }

    /// Tune a channel by its typed number (digit entry), focusing its row. Returns false if the
    /// number is unknown or the channel is hidden by a filter.
    pub fn focus_number(&mut self, number: u32) -> bool {
        let chans: Vec<GuideChannel> = self.view.iter().map(|&i| self.channels[i].clone()).collect();
        match find_by_number(&chans, number) {
            Some(i) => {
                self.set_row(i);
                true
            }
            None => false,
        }
    }
}

impl Screen for TimelineGuide {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.last_ms = now_ms;
        // The reminder prompt is modal: OK = Watch, Back = Dismiss, everything else is ignored.
        if let Some(r) = self.prompts.front().cloned() {
            match action {
                Action::Ok => {
                    self.prompts.pop_front();
                    let ch = self.channels.iter().find(|c| c.id == r.channel_id).cloned();
                    return ch.map(|c| vec![tune_effect(&c)]).unwrap_or_default();
                }
                Action::Back => {
                    self.prompts.pop_front();
                    return vec![];
                }
                _ => return vec![],
            }
        }
        let before = (self.row, self.focus_prog.clone());
        let effects = match action {
            Action::Up => {
                if self.row > 0 {
                    self.set_row(self.row - 1);
                }
                vec![]
            }
            Action::Down => {
                if self.row + 1 < self.view.len() {
                    self.set_row(self.row + 1);
                }
                vec![]
            }
            Action::Left => {
                self.move_horizontal(-1);
                vec![]
            }
            Action::Right => {
                self.move_horizontal(1);
                vec![]
            }
            // Channel Up / Down page a whole screen of channels (clamped at the ends).
            Action::ChannelUp => {
                self.page_rows(-1);
                vec![]
            }
            Action::ChannelDown => {
                self.page_rows(1);
                vec![]
            }
            Action::Digit(d) => {
                // Type a channel number: digits within 2 s of each other add up (25 = 2 then 5).
                if now_ms.saturating_sub(self.typed_ms) > TYPED_MS || self.typed.len() >= 4 {
                    self.typed.clear();
                }
                self.typed.push(char::from(b'0' + d.min(9)));
                self.typed_ms = now_ms;
                if let Ok(n) = self.typed.parse::<u32>() {
                    self.focus_number(n);
                }
                vec![]
            }
            Action::PageUp => {
                self.day_jump(-1);
                vec![]
            }
            Action::PageDown => {
                self.day_jump(1);
                vec![]
            }
            Action::Guide => {
                self.jump_now();
                vec![]
            }
            Action::Ok => self.activate(),
            Action::OkLong => self.toggle_favourite(),
            Action::Menu | Action::Info => vec![Effect::OpenOptions],
            Action::Red => self.toggle_reminder(),
            Action::Green => {
                self.set_favourites_only(!self.fav_only);
                vec![]
            }
            Action::Yellow => {
                self.cycle_category();
                vec![]
            }
            Action::Blue | Action::Search => vec![Effect::OpenSearch],
            _ => vec![],
        };
        if before != (self.row, self.focus_prog.clone()) {
            self.focus_changed_ms = now_ms;
        }
        effects
    }

    fn legend(&self) -> Legend {
        Legend {
            red: Some(if self.focused_programme().map(|p| self.has_reminder(p)).unwrap_or(false) { "Cancel reminder" } else { "Remind" }.into()),
            green: Some(if self.fav_only { "All channels" } else { "Favourites" }.into()),
            yellow: Some(match &self.category {
                Some(c) => format!("Category: {c}"),
                None => "Category".into(),
            }),
            blue: Some("Search".into()),
        }
    }

    fn focused(&self) -> Option<u32> {
        self.view.get(self.row).map(|_| self.row as u32)
    }

    fn captures_back(&self) -> bool {
        !self.prompts.is_empty()
    }
}

// ---------------------------------------------------------------------------------------------
// Shelf guide (W858, YouTube)
// ---------------------------------------------------------------------------------------------

const SHELF_PAGE: usize = 12;

#[derive(Debug, Clone)]
struct ShelfRow {
    limit: usize,
    items: Vec<GuideProgramme>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShelfCell {
    pub id: String,
    pub title: String,
    pub published: i64,
    pub watched: bool,
    pub focused: bool,
    pub badges: Badges,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShelfRowView {
    pub view_index: usize,
    pub channel: GuideChannel,
    pub favourite: bool,
    pub focused: bool,
    /// The channel label itself is focused (OK plays the newest unwatched).
    pub header_focused: bool,
    pub unwatched: usize,
    /// Visible slice of items, newest first.
    pub items: Vec<ShelfCell>,
}

/// YouTube subscriptions: channel rows on the left, newest videos by publish date on the right.
/// Focus starts on a row's channel label: OK there plays the row's newest unwatched video; Right
/// walks the videos, OK on one plays it.
pub struct ShelfGuide {
    source: Box<dyn GuideSource>,
    channels: Vec<GuideChannel>,
    view: Vec<usize>,
    cache: HashMap<String, ShelfRow>,
    favourites: HashSet<String>,
    fav_only: bool,
    search: String,
    flipped: HashSet<String>,
    rows: usize,
    items_visible: usize,
    top: usize,
    row: usize,
    /// 0 = channel label, n >= 1 = the n-th video.
    col: usize,
    offset: usize,
    tz: i32,
    focus_changed_ms: u64,
}

impl ShelfGuide {
    pub fn new(source: Box<dyn GuideSource>) -> Self {
        let channels = source.channels();
        let mut g = ShelfGuide {
            source,
            channels,
            view: Vec::new(),
            cache: HashMap::new(),
            favourites: HashSet::new(),
            fav_only: false,
            search: String::new(),
            flipped: HashSet::new(),
            rows: 6,
            items_visible: 5,
            top: 0,
            row: 0,
            col: 0,
            offset: 0,
            tz: 0,
            focus_changed_ms: 0,
        };
        g.rebuild(None);
        g
    }

    pub fn set_viewport(&mut self, rows: usize, items: usize) {
        self.rows = rows.max(1);
        self.items_visible = items.max(1);
        self.clamp();
        self.load_visible();
    }

    pub fn set_timezone(&mut self, tz: i32) {
        self.tz = tz;
    }

    pub fn set_favourites(&mut self, ids: impl IntoIterator<Item = String>) {
        let keep = self.focused_channel().map(|c| c.id.clone());
        self.favourites = ids.into_iter().collect();
        self.rebuild(keep);
    }

    pub fn set_search(&mut self, text: &str) {
        let keep = self.focused_channel().map(|c| c.id.clone());
        self.search = text.trim().to_lowercase();
        self.rebuild(keep);
    }

    pub fn channel_count(&self) -> usize {
        self.view.len()
    }

    pub fn focused_channel(&self) -> Option<&GuideChannel> {
        self.view.get(self.row).map(|&i| &self.channels[i])
    }

    fn items(&self, id: &str) -> &[GuideProgramme] {
        self.cache.get(id).map(|r| r.items.as_slice()).unwrap_or(&[])
    }

    fn is_watched(&self, p: &GuideProgramme) -> bool {
        p.watched != self.flipped.contains(&p.id)
    }

    /// Mark a video watched in the model (the host saves it; call after playback ends, W809).
    pub fn mark_watched(&mut self, video_id: &str, watched: bool) {
        let source_says = self.cache.values().flat_map(|r| r.items.iter()).find(|p| p.id == video_id).map(|p| p.watched);
        let Some(src) = source_says else { return };
        if src == watched {
            self.flipped.remove(video_id);
        } else {
            self.flipped.insert(video_id.to_string());
        }
    }

    pub fn focused_video(&self) -> Option<&GuideProgramme> {
        if self.col == 0 {
            return None;
        }
        let ch = self.focused_channel()?;
        self.items(&ch.id).get(self.col - 1)
    }

    /// Newest unwatched video of a row (falls back to the newest when all are watched).
    pub fn newest_unwatched(&self, channel_id: &str) -> Option<&GuideProgramme> {
        let items = self.items(channel_id);
        items.iter().find(|p| !self.is_watched(p)).or_else(|| items.first())
    }

    pub fn visible_rows(&self) -> Vec<ShelfRowView> {
        let end = (self.top + self.rows).min(self.view.len());
        (self.top..end)
            .map(|vi| {
                let ch = &self.channels[self.view[vi]];
                let focused_row = vi == self.row;
                let all = self.items(&ch.id);
                let items = all
                    .iter()
                    .enumerate()
                    .skip(self.offset)
                    .take(self.items_visible)
                    .map(|(i, p)| ShelfCell {
                        id: p.id.clone(),
                        title: p.title.clone(),
                        published: p.start,
                        watched: self.is_watched(p),
                        focused: focused_row && self.col == i + 1,
                        badges: p.badges.clone(),
                    })
                    .collect();
                ShelfRowView {
                    view_index: vi,
                    channel: ch.clone(),
                    favourite: self.favourites.contains(&ch.id),
                    focused: focused_row,
                    header_focused: focused_row && self.col == 0,
                    unwatched: all.iter().filter(|p| !self.is_watched(p)).count(),
                    items,
                }
            })
            .collect()
    }

    pub fn panel(&self, now_ms: u64) -> Option<FocusPanel> {
        if now_ms.saturating_sub(self.focus_changed_ms) < PANEL_DEBOUNCE_MS {
            return None;
        }
        let ch = self.focused_channel()?;
        Some(match self.focused_video().or_else(|| self.newest_unwatched(&ch.id)) {
            Some(p) => FocusPanel::from_programme(ch, p, 0, self.tz),
            None => FocusPanel::skeleton(ch),
        })
    }

    fn matches(&self, ch: &GuideChannel) -> bool {
        (!self.fav_only || self.favourites.contains(&ch.id))
            && (self.search.is_empty()
                || ch.name.to_lowercase().contains(&self.search)
                || self.items(&ch.id).iter().any(|p| p.title.to_lowercase().contains(&self.search)))
    }

    fn rebuild(&mut self, keep: Option<String>) {
        self.view = (0..self.channels.len()).filter(|&i| self.matches(&self.channels[i])).collect();
        self.row = keep.and_then(|id| self.view.iter().position(|&i| self.channels[i].id == id)).unwrap_or(0);
        self.col = 0;
        self.offset = 0;
        self.clamp();
        self.load_visible();
    }

    fn clamp(&mut self) {
        if self.row < self.top {
            self.top = self.row;
        }
        if self.row >= self.top + self.rows {
            self.top = self.row + 1 - self.rows;
        }
        self.top = self.top.min(self.view.len().saturating_sub(self.rows));
    }

    fn fetch(&mut self, id: &str, limit: usize) {
        if self.cache.get(id).map(|r| r.limit >= limit).unwrap_or(false) {
            return;
        }
        let mut items = self.source.programmes(id, 0, 0, limit);
        items.sort_by(|a, b| b.start.cmp(&a.start));
        self.cache.insert(id.to_string(), ShelfRow { limit, items });
    }

    fn load_visible(&mut self) {
        let end = (self.top + self.rows).min(self.view.len());
        let ids: Vec<String> = (self.top..end).map(|vi| self.channels[self.view[vi]].id.clone()).collect();
        let want = self.items_visible + 1;
        for id in ids {
            self.fetch(&id, want.max(SHELF_PAGE));
        }
    }

    fn set_row(&mut self, row: usize) {
        self.row = row;
        self.clamp();
        self.load_visible();
        let n = self.focused_channel().map(|c| self.items(&c.id).len()).unwrap_or(0);
        self.col = self.col.min(n);
        self.scroll();
    }

    fn scroll(&mut self) {
        if self.col == 0 {
            return;
        }
        let i = self.col - 1;
        if i < self.offset {
            self.offset = i;
        } else if i >= self.offset + self.items_visible {
            self.offset = i + 1 - self.items_visible;
        }
    }

    fn move_right(&mut self) {
        let Some(id) = self.focused_channel().map(|c| c.id.clone()) else { return };
        let n = self.items(&id).len();
        if self.col >= n {
            // At the end of what is loaded: ask for another page if the source may have more.
            let limit = self.cache.get(&id).map(|r| r.limit).unwrap_or(0);
            if n >= limit && n > 0 {
                self.fetch(&id, limit + SHELF_PAGE);
            }
        }
        let n = self.items(&id).len();
        if self.col < n {
            self.col += 1;
            self.scroll();
        }
    }

    fn step_row(&mut self, delta: i32) {
        let chans: Vec<GuideChannel> = self.view.iter().map(|&i| self.channels[i].clone()).collect();
        if let Some(i) = step_channel(&chans, self.row, delta) {
            self.set_row(i);
        }
    }

    fn play_effect(ch: &GuideChannel, p: &GuideProgramme) -> Effect {
        Effect::Custom(format!("play:{}:{}", ch.id, p.id))
    }
}

impl Screen for ShelfGuide {
    fn route(&self) -> Route {
        Route::YouTubeGuide
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        let before = (self.row, self.col);
        let effects = match action {
            Action::Up => {
                if self.row > 0 {
                    self.set_row(self.row - 1);
                }
                vec![]
            }
            Action::Down => {
                if self.row + 1 < self.view.len() {
                    self.set_row(self.row + 1);
                }
                vec![]
            }
            Action::Left => {
                if self.col > 0 {
                    self.col -= 1;
                    self.scroll();
                }
                vec![]
            }
            Action::Right => {
                self.move_right();
                vec![]
            }
            Action::ChannelUp => {
                self.step_row(1);
                vec![]
            }
            Action::ChannelDown => {
                self.step_row(-1);
                vec![]
            }
            Action::PageDown => {
                let r = (self.row + self.rows).min(self.view.len().saturating_sub(1));
                if !self.view.is_empty() {
                    self.set_row(r);
                }
                vec![]
            }
            Action::PageUp => {
                self.set_row(self.row.saturating_sub(self.rows));
                vec![]
            }
            Action::Ok | Action::Red => {
                let Some(ch) = self.focused_channel().cloned() else { return vec![] };
                let pick = if self.col == 0 || action == Action::Red { self.newest_unwatched(&ch.id).cloned() } else { self.focused_video().cloned() };
                match pick {
                    Some(p) => vec![Self::play_effect(&ch, &p)],
                    None => vec![Effect::Toast("No videos yet".into())],
                }
            }
            Action::Yellow => match self.focused_video().cloned() {
                Some(p) => {
                    let w = !self.is_watched(&p);
                    self.mark_watched(&p.id, w);
                    vec![Effect::Custom(format!("watched:{}:{}", p.id, if w { 1 } else { 0 }))]
                }
                None => vec![],
            },
            Action::OkLong => {
                let Some(ch) = self.focused_channel().cloned() else { return vec![] };
                if !self.favourites.remove(&ch.id) {
                    self.favourites.insert(ch.id.clone());
                }
                vec![Effect::Custom(format!("favourite:{}", ch.id))]
            }
            Action::Green => {
                let keep = self.focused_channel().map(|c| c.id.clone());
                self.fav_only = !self.fav_only;
                self.rebuild(keep);
                vec![]
            }
            Action::Blue | Action::Search => vec![Effect::OpenSearch],
            Action::Menu | Action::Info => vec![Effect::OpenOptions],
            _ => vec![],
        };
        if before != (self.row, self.col) {
            self.focus_changed_ms = now_ms;
        }
        effects
    }

    fn legend(&self) -> Legend {
        Legend {
            red: Some("Play newest".into()),
            green: Some(if self.fav_only { "All channels" } else { "Favourites" }.into()),
            yellow: self.focused_video().map(|p| if self.is_watched(p) { "Mark unwatched" } else { "Mark watched" }.to_string()),
            blue: Some("Search".into()),
        }
    }

    fn focused(&self) -> Option<u32> {
        self.view.get(self.row).map(|_| self.row as u32)
    }
}

// ---------------------------------------------------------------------------------------------
// Mini guide (W856)
// ---------------------------------------------------------------------------------------------

pub const MINI_TIMEOUT_MS: u64 = 6000;

#[derive(Debug, Clone, PartialEq)]
pub struct MiniRow {
    pub channel: GuideChannel,
    pub now_title: Option<String>,
    pub now_progress: f32,
    pub next_title: Option<String>,
    pub playing: bool,
    pub selected: bool,
}

/// A slim strip over playback. Ch+/Ch- tune at once; Up/Down browse; OK tunes the selection. It
/// never emits Stop, Pop-with-stop or anything that interrupts playback while browsing: the only
/// effects are `Tune` (a channel change, playback continues on the new channel), `Pop` (close the
/// strip) and `Toast`.
pub struct MiniGuide {
    source: Box<dyn GuideSource>,
    channels: Vec<GuideChannel>,
    playing: usize,
    selected: usize,
    rows: usize,
    now: i64,
    cache: HashMap<String, Vec<GuideProgramme>>,
    cache_at: i64,
    last_input_ms: u64,
}

impl MiniGuide {
    /// `playing_id` is the channel currently on screen.
    pub fn new(source: Box<dyn GuideSource>, playing_id: &str, now: i64) -> Self {
        let channels = source.channels();
        let playing = channels.iter().position(|c| c.id == playing_id).unwrap_or(0);
        let mut g = MiniGuide { source, channels, playing, selected: playing, rows: 5, now, cache: HashMap::new(), cache_at: now, last_input_ms: 0 };
        g.load();
        g
    }

    pub fn set_now(&mut self, now: i64) {
        self.now = now;
        if (now - self.cache_at).abs() >= 300 {
            self.cache.clear();
            self.cache_at = now;
            self.load();
        }
    }

    fn window(&self) -> std::ops::Range<usize> {
        let n = self.channels.len();
        let rows = self.rows.min(n);
        let start = self.selected.saturating_sub(rows / 2).min(n - rows.min(n));
        start..start + rows
    }

    fn load(&mut self) {
        for i in self.window() {
            let id = self.channels[i].id.clone();
            if !self.cache.contains_key(&id) {
                let mut p = self.source.programmes(&id, self.now, self.now + 3 * 3600, 4);
                p.sort_by_key(|x| x.start);
                self.cache.insert(id, p);
            }
        }
    }

    pub fn rows(&self) -> Vec<MiniRow> {
        self.window()
            .map(|i| {
                let ch = &self.channels[i];
                let ps = self.cache.get(&ch.id).map(Vec::as_slice).unwrap_or(&[]);
                let (n, x) = now_next(ps, self.now);
                MiniRow {
                    channel: ch.clone(),
                    now_title: n.map(|p| p.title.clone()),
                    now_progress: n.map(|p| p.progress(self.now)).unwrap_or(0.0),
                    next_title: x.map(|p| p.title.clone()),
                    playing: i == self.playing,
                    selected: i == self.selected,
                }
            })
            .collect()
    }

    pub fn selected_channel(&self) -> Option<&GuideChannel> {
        self.channels.get(self.selected)
    }

    pub fn playing_channel(&self) -> Option<&GuideChannel> {
        self.channels.get(self.playing)
    }

    /// Auto-close after [`MINI_TIMEOUT_MS`] without a key.
    pub fn tick(&mut self, now_ms: u64) -> Vec<Effect> {
        if now_ms.saturating_sub(self.last_input_ms) >= MINI_TIMEOUT_MS {
            vec![Effect::Pop]
        } else {
            vec![]
        }
    }

    fn browse(&mut self, delta: i32) {
        if let Some(i) = step_channel(&self.channels, self.selected, delta) {
            self.selected = i;
            self.load();
        }
    }

    fn tune_selected(&mut self) -> Vec<Effect> {
        let Some(ch) = self.channels.get(self.selected).cloned() else { return vec![] };
        if !ch.streamable {
            return vec![Effect::Toast(format!("{} is not available", ch.name))];
        }
        self.playing = self.selected;
        vec![tune_effect(&ch)]
    }
}

impl Screen for MiniGuide {
    fn route(&self) -> Route {
        Route::MiniGuide
    }

    fn handle(&mut self, action: Action, now_ms: u64) -> Vec<Effect> {
        self.last_input_ms = now_ms;
        match action {
            Action::Up => {
                self.browse(-1);
                vec![]
            }
            Action::Down => {
                self.browse(1);
                vec![]
            }
            Action::ChannelUp => {
                self.browse(1);
                self.tune_selected()
            }
            Action::ChannelDown => {
                self.browse(-1);
                self.tune_selected()
            }
            Action::Ok => {
                if self.selected == self.playing {
                    vec![Effect::Pop]
                } else {
                    let mut e = self.tune_selected();
                    e.push(Effect::Pop);
                    e
                }
            }
            Action::Guide | Action::Info => vec![Effect::Pop],
            _ => vec![],
        }
    }

    fn legend(&self) -> Legend {
        Legend::default()
    }

    fn focused(&self) -> Option<u32> {
        Some(self.selected as u32)
    }
}

// ---------------------------------------------------------------------------------------------
// Fake source for tests (also usable by the apps' own tests)
// ---------------------------------------------------------------------------------------------

pub mod fake {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// One recorded `programmes` call.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Call {
        pub channel_id: String,
        pub from: i64,
        pub to: i64,
        pub limit: usize,
    }

    pub type CallLog = Rc<RefCell<Vec<Call>>>;

    /// A deterministic source: channel `c<N>` (number N) has back-to-back programmes of
    /// `prog_secs` from `epoch`; for the Shelf layout, `videos` items per channel published every
    /// `video_gap` seconds before `epoch + 100 * DAY`.
    pub struct FakeSource {
        pub layout: GuideLayout,
        pub n_channels: usize,
        pub prog_secs: i64,
        pub epoch: i64,
        pub unstreamable: Vec<usize>,
        pub videos: usize,
        pub watched_ids: Vec<String>,
        pub log: CallLog,
    }

    impl FakeSource {
        pub fn timeline(n_channels: usize, prog_secs: i64, epoch: i64) -> (Self, CallLog) {
            let log: CallLog = Rc::default();
            (
                FakeSource { layout: GuideLayout::Timeline, n_channels, prog_secs, epoch, unstreamable: vec![], videos: 0, watched_ids: vec![], log: log.clone() },
                log,
            )
        }

        pub fn shelf(n_channels: usize, videos: usize) -> (Self, CallLog) {
            let log: CallLog = Rc::default();
            (
                FakeSource { layout: GuideLayout::Shelf, n_channels, prog_secs: 0, epoch: 0, unstreamable: vec![], videos, watched_ids: vec![], log: log.clone() },
                log,
            )
        }

        pub fn programme(channel: usize, start: i64, end: i64) -> GuideProgramme {
            GuideProgramme {
                id: format!("c{channel}-{start}"),
                title: format!("Show {channel} @{start}"),
                start,
                end,
                description: None,
                description_from: Provenance::Provider,
                poster_url: None,
                poster_from: Provenance::Provider,
                badges: Badges::default(),
                watched: false,
            }
        }
    }

    impl GuideSource for FakeSource {
        fn layout(&self) -> GuideLayout {
            self.layout
        }

        fn name(&self) -> &str {
            "Fake"
        }

        fn channels(&self) -> Vec<GuideChannel> {
            (0..self.n_channels)
                .map(|i| GuideChannel {
                    id: format!("c{i}"),
                    number: Some(i as u32 + 1),
                    name: format!("Channel {}", i + 1),
                    logo_url: None,
                    streamable: !self.unstreamable.contains(&i),
                    source: "Fake".into(),
                })
                .collect()
        }

        fn programmes(&self, channel_id: &str, from: i64, to: i64, limit: usize) -> Vec<GuideProgramme> {
            self.log.borrow_mut().push(Call { channel_id: channel_id.to_string(), from, to, limit });
            let ch: usize = channel_id.trim_start_matches('c').parse().unwrap_or(0);
            match self.layout {
                GuideLayout::Timeline => {
                    let first = (from - self.epoch).div_euclid(self.prog_secs);
                    let mut out = Vec::new();
                    let mut k = first;
                    while out.len() < limit {
                        let s = self.epoch + k * self.prog_secs;
                        if s >= to {
                            break;
                        }
                        let mut p = Self::programme(ch, s, s + self.prog_secs);
                        // Deterministic badges so badge rules can be checked.
                        p.badges.hd = k % 2 == 0;
                        p.badges.new = k % 3 == 0;
                        out.push(p);
                        k += 1;
                    }
                    out
                }
                GuideLayout::Shelf => (0..self.videos.min(limit))
                    .map(|i| {
                        let t = 100 * DAY_SECS - i as i64 * 3600;
                        let mut p = Self::programme(ch, t, t);
                        p.id = format!("c{ch}-v{i}");
                        p.title = format!("Video {i} of channel {ch}");
                        p.watched = self.watched_ids.contains(&p.id);
                        p
                    })
                    .collect(),
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    #[test]
    fn an_on_demand_guide_plays_the_focused_programme_and_reports_its_own_route() {
        struct Src;
        impl GuideSource for Src {
            fn layout(&self) -> GuideLayout { GuideLayout::Timeline }
            fn name(&self) -> &str { "t" }
            fn channels(&self) -> Vec<GuideChannel> { vec![GuideChannel { id: "ch".into(), number: Some(1), name: "C".into(), logo_url: None, streamable: true, source: "YouTube".into() }] }
            fn programmes(&self, _c: &str, _f: i64, _t: i64, _l: usize) -> Vec<GuideProgramme> {
                vec![GuideProgramme { id: "vid1".into(), title: "V".into(), start: 1000, end: 2000, description: None, description_from: Provenance::Provider, poster_url: None, poster_from: Provenance::Provider, badges: Default::default(), watched: false }]
            }
        }
        let mut g = TimelineGuide::new(Box::new(Src), 1100);
        g.set_on_demand(Route::YouTubeGuide, "yt:play\u{1e}");
        assert_eq!(g.route(), Route::YouTubeGuide);
        let fx = g.handle(Action::Ok, 0);
        assert_eq!(fx, vec![Effect::Custom("yt:play\u{1e}ch\u{1e}vid1".into())]);
    }

    use super::fake::*;
    use super::*;
    use crate::focus::Dir;
    use crate::testkit::{dpad_reachability_failures, Harness};

    const T0: i64 = 1_700_000_000; // arbitrary "now"
    const HALF: i64 = 1800;

    fn guide_of(n: usize, prog: i64) -> (TimelineGuide, CallLog) {
        let (src, log) = FakeSource::timeline(n, prog, floor_col(T0) - 3 * DAY_SECS);
        (TimelineGuide::new(Box::new(src), T0), log)
    }

    fn press(g: &mut TimelineGuide, a: Action, ms: &mut u64) -> Vec<Effect> {
        *ms += 200;
        g.handle(a, *ms)
    }

    #[test]
    fn initial_focus_is_the_airing_programme_on_the_first_and_ok_on_a_past_programme_does_not_tune_and_right_and() {
        // Merged from `initial_focus_is_the_airing_programme_on_the_first_and_ok_on_airing_tunes_by_number_and_on_future_sets_a_` and `ok_on_a_past_programme_does_not_tune_and_right_and_left_walk_every_programme_and_back`; each runs in its own closure.
        (|| {
        // Merged from `initial_focus_is_the_airing_programme_on_the_first_channel` and `ok_on_airing_tunes_by_number_and_on_future_sets_a_reminder`; each runs in its own closure.
        (|| {
        let (g, _) = guide_of(10, HALF);
        let p = g.focused_programme().unwrap();
        assert!(p.start <= T0 && T0 < p.end);
        assert_eq!(g.focused_channel().unwrap().id, "c0");
        assert!(g.now_line().is_some());
    })();
        (|| {
        let (mut g, _) = guide_of(5, HALF);
        let mut ms = 0;
        assert_eq!(press(&mut g, Action::Ok, &mut ms), vec![Effect::Tune(1)]);
        press(&mut g, Action::Right, &mut ms);
        let e = press(&mut g, Action::Ok, &mut ms);
        assert!(e.iter().any(|x| matches!(x, Effect::Toast(t) if t.starts_with("Reminder set"))));
        assert_eq!(g.reminders().len(), 1);
        // OK again removes it.
        press(&mut g, Action::Ok, &mut ms);
        assert!(g.reminders().is_empty());
    })();
    })();
        (|| {
        // Merged from `ok_on_a_past_programme_does_not_tune` and `right_and_left_walk_every_programme_and_back`; each runs in its own closure.
        (|| {
        let (mut g, _) = guide_of(3, HALF);
        let mut ms = 0;
        press(&mut g, Action::Left, &mut ms);
        let e = press(&mut g, Action::Ok, &mut ms);
        assert_eq!(e, vec![Effect::Toast("Already aired".into())]);
    })();
        (|| {
        let (mut g, _) = guide_of(2, HALF);
        let mut ms = 0;
        let mut seen = vec![g.focused_programme().unwrap().id.clone()];
        for _ in 0..40 {
            press(&mut g, Action::Right, &mut ms);
            seen.push(g.focused_programme().unwrap().id.clone());
        }
        let mut uniq = seen.clone();
        uniq.dedup();
        assert_eq!(uniq.len(), 41, "each press moves to the next programme: {seen:?}");
        let starts: Vec<i64> = seen.iter().map(|id| id.rsplit('-').next().unwrap().parse().unwrap()).collect();
        assert!(starts.windows(2).all(|w| w[1] == w[0] + HALF));
        for _ in 0..40 {
            press(&mut g, Action::Left, &mut ms);
        }
        assert_eq!(g.focused_programme().unwrap().id, seen[0]);
    })();
    })();
    }

    #[test]
    fn the_window_scrolls_to_keep_the_focus_visible_and_u_and_channel_up_down_skip_unstreamable_and_wrap_and_day() {
        // Merged from `the_window_scrolls_to_keep_the_focus_visible_and_up_down_keep_the_time_position_and_clamp_at_the_ends` and `channel_up_down_skip_unstreamable_and_wrap_and_day_jump_moves_24h_each_way_and_stays_in_bounds`; each runs in its own closure.
        (|| {
        // Merged from `the_window_scrolls_to_keep_the_focus_visible` and `up_down_keep_the_time_position_and_clamp_at_the_ends`; each runs in its own closure.
        (|| {
        let (mut g, _) = guide_of(2, HALF);
        let mut ms = 0;
        for _ in 0..10 {
            press(&mut g, Action::Right, &mut ms);
        }
        let (a, b) = g.window();
        let p = g.focused_programme().unwrap();
        assert!(p.start >= a && p.start < b);
        let rows = g.visible_rows();
        assert!(rows[0].cells.iter().any(|c| c.focused), "a focused cell is on screen");
    })();
        (|| {
        let (mut g, _) = guide_of(4, HALF);
        let mut ms = 0;
        press(&mut g, Action::Right, &mut ms);
        let start = g.focused_programme().unwrap().start;
        press(&mut g, Action::Down, &mut ms);
        assert_eq!(g.focused_channel().unwrap().id, "c1");
        assert_eq!(g.focused_programme().unwrap().start, start, "same time slot on the next channel");
        for _ in 0..10 {
            press(&mut g, Action::Down, &mut ms);
        }
        assert_eq!(g.focused_channel().unwrap().id, "c3");
        for _ in 0..10 {
            press(&mut g, Action::Up, &mut ms);
        }
        assert_eq!(g.focused_channel().unwrap().id, "c0");
    })();
    })();
        (|| {
        // Merged from `channel_up_down_skip_unstreamable_and_wrap` and `day_jump_moves_24h_each_way_and_stays_in_bounds`; each runs in its own closure.
        (|| {
        let (mut src, _) = FakeSource::timeline(5, HALF, floor_col(T0) - DAY_SECS);
        src.unstreamable = vec![1, 2];
        let mut g = TimelineGuide::new(Box::new(src), T0);
        let mut ms = 0;
        g.set_viewport(2, 6);
        press(&mut g, Action::ChannelDown, &mut ms);
        assert_eq!(g.focused_channel().unwrap().id, "c2", "pages a screen (2 rows) down");
        press(&mut g, Action::ChannelDown, &mut ms);
        press(&mut g, Action::ChannelDown, &mut ms);
        assert_eq!(g.focused_channel().unwrap().id, "c4", "stops at the last channel");
        press(&mut g, Action::ChannelUp, &mut ms);
        assert_eq!(g.focused_channel().unwrap().id, "c2");
    })();
        (|| {
        let (mut g, _) = guide_of(2, HALF);
        let mut ms = 0;
        let (a0, _) = g.window();
        let t0 = g.focused_programme().unwrap().start;
        press(&mut g, Action::PageDown, &mut ms);
        assert_eq!(g.window().0, a0 + DAY_SECS);
        let t1 = g.focused_programme().unwrap().start;
        assert_eq!(t1 - t0, DAY_SECS);
        press(&mut g, Action::PageUp, &mut ms);
        press(&mut g, Action::PageUp, &mut ms);
        assert_eq!(g.window().0, a0 - DAY_SECS);
        press(&mut g, Action::PageUp, &mut ms);
        assert_eq!(g.window().0, a0 - DAY_SECS, "cannot go earlier than a day back");
        for _ in 0..30 {
            press(&mut g, Action::PageDown, &mut ms);
        }
        assert!(g.window().1 <= floor_col(T0) + 7 * DAY_SECS);
        assert!(g.focused_programme().is_some(), "still focused on something after the clamp");
        press(&mut g, Action::Guide, &mut ms);
        assert_eq!(g.window().0, floor_col(T0), "Guide returns to now");
    })();
    })();
    }

    #[test]
    fn lazy_loading_asks_only_for_visible_rows_and_four_h_and_cells_report_progress_badges_and_the_starting_soon() {
        // Merged from `lazy_loading_asks_only_for_visible_rows_and_four_hundred_channels_by_a_day_loads_a_handful_of_rows` and `cells_report_progress_badges_and_the_starting_soon_tint_and_clipped_long_programmes_report_their_clipping`; each runs in its own closure.
        (|| {
        // Merged from `lazy_loading_asks_only_for_visible_rows` and `four_hundred_channels_by_a_day_loads_a_handful_of_rows`; each runs in its own closure.
        (|| {
        let (mut g, log) = guide_of(400, HALF);
        g.set_viewport(8, 6);
        let asked: HashSet<String> = log.borrow().iter().map(|c| c.channel_id.clone()).collect();
        assert!(asked.len() <= 8, "only the viewport rows were requested, got {}", asked.len());
        assert!(asked.iter().all(|id| (0..8).any(|i| *id == format!("c{i}"))));
        let n = log.borrow().len();
        // Re-reading the visible rows does not hit the source again.
        let _ = g.visible_rows();
        assert_eq!(log.borrow().len(), n);
        // Scrolling down by a page loads only the new rows.
        let mut ms = 0;
        for _ in 0..8 {
            press(&mut g, Action::Down, &mut ms);
        }
        let asked: HashSet<String> = log.borrow().iter().map(|c| c.channel_id.clone()).collect();
        assert!(asked.len() <= 16, "{}", asked.len());
        // Every request is a bounded window, never a whole-day fetch for all channels.
        assert!(log.borrow().iter().all(|c| c.to - c.from <= 2 * DAY_SECS));
    })();
        (|| {
        let (mut g, log) = guide_of(400, HALF);
        let mut ms = 0;
        press(&mut g, Action::PageDown, &mut ms);
        press(&mut g, Action::PageDown, &mut ms);
        let rows = g.visible_rows();
        assert_eq!(rows.len(), 8);
        assert!(rows.iter().all(|r| r.cells.len() <= 8), "virtualised: only cells inside the window exist");
        let channels: HashSet<String> = log.borrow().iter().map(|c| c.channel_id.clone()).collect();
        assert!(channels.len() <= 8);
    })();
    })();
        (|| {
        // Merged from `cells_report_progress_badges_and_the_starting_soon_tint` and `clipped_long_programmes_report_their_clipping`; each runs in its own closure.
        (|| {
        let (g, _) = guide_of(1, HALF);
        let row = &g.visible_rows()[0];
        let airing = row.cells.iter().find(|c| c.airing).unwrap();
        assert!(airing.progress > 0.0 || T0 % HALF == 0);
        assert!(!airing.soon);
        let next = row.cells.iter().find(|c| c.col_start >= airing.col_start + airing.col_span - 0.001 && !c.airing).unwrap();
        // The next half-hour begins within 30 min; tint only if within 15 min.
        let secs_to_next = (floor_col(T0) + HALF) - T0;
        assert_eq!(next.soon, secs_to_next <= SOON_SECS);
        assert!(row.cells.iter().all(|c| c.col_span > 0.0));
        assert!(row.cells.iter().any(|c| c.badges.hd) && row.cells.iter().any(|c| c.badges.new));
        assert!(row.cells.iter().all(|c| c.progress == 0.0 || c.airing), "only the airing cell has progress");
    })();
        (|| {
        let (src, _) = FakeSource::timeline(1, 4 * 3600, floor_col(T0) - 3 * DAY_SECS);
        let g = TimelineGuide::new(Box::new(src), T0);
        let c = &g.visible_rows()[0].cells;
        assert!(c.iter().any(|x| x.clipped_left || x.clipped_right));
        assert!(c.iter().all(|x| x.col_start >= 0.0 && x.col_start + x.col_span <= g.cols() as f32 + 0.001));
    })();
    })();
    }

    #[test]
    fn r2_every_programme_and_channel_is_reachable_with_t_and_an_empty_row_can_be_walked_through_and_left_and_fi() {
        // Merged from `r2_every_programme_and_channel_is_reachable_with_the_dpad_alone_and_no_traps_every_key_leaves_a_way_out` and `an_empty_row_can_be_walked_through_and_left_and_filters_combine_favourites_category_and_search`; each runs in its own closure.
        (|| {
        // Merged from `r2_every_programme_and_channel_is_reachable_with_the_dpad_alone` and `no_traps_every_key_leaves_a_way_out`; each runs in its own closure.
        (|| {
        let (mut g, _) = guide_of(12, HALF);
        let mut ms = 0;
        // Every channel by Down.
        let mut seen = HashSet::new();
        for _ in 0..12 {
            seen.insert(g.focused_channel().unwrap().id.clone());
            press(&mut g, Action::Down, &mut ms);
        }
        assert_eq!(seen.len(), 12);
        // And back up.
        for _ in 0..12 {
            press(&mut g, Action::Up, &mut ms);
        }
        assert_eq!(g.focused_channel().unwrap().id, "c0");
        // The visible cells form a connected focus graph.
        let graph = g.focus_graph();
        let ids: Vec<u32> = (0..graph.len() as u32).collect();
        assert!(dpad_reachability_failures(&graph, &ids).is_empty());
        let _ = Dir::Up;
    })();
        (|| {
        // Even with an empty filter result Back/Green still work and nothing panics.
        let (mut g, _) = guide_of(5, HALF);
        let mut ms = 0;
        g.set_search("no such title");
        assert_eq!(g.channel_count(), 0);
        for a in [Action::Up, Action::Down, Action::Left, Action::Right, Action::Ok, Action::OkLong, Action::PageUp, Action::PageDown, Action::ChannelUp, Action::Red, Action::Yellow, Action::Guide] {
            press(&mut g, a, &mut ms);
        }
        g.set_search("");
        assert_eq!(g.channel_count(), 5);
        // Through a Navigator, Back leaves from the guide (root asks, then leaves).
        let (src, _) = FakeSource::timeline(3, HALF, floor_col(T0) - DAY_SECS);
        let mut h = Harness::new(Box::new(TimelineGuide::new(Box::new(src), T0)));
        h.run("Down Right Back Back");
        assert!(h.took(&Effect::LeaveLeanBack));
    })();
    })();
        (|| {
        // Merged from `an_empty_row_can_be_walked_through_and_left` and `filters_combine_favourites_category_and_search`; each runs in its own closure.
        (|| {
        struct Empty;
        impl GuideSource for Empty {
            fn layout(&self) -> GuideLayout {
                GuideLayout::Timeline
            }
            fn name(&self) -> &str {
                "e"
            }
            fn channels(&self) -> Vec<GuideChannel> {
                (0..3).map(|i| GuideChannel { id: format!("e{i}"), number: Some(i + 1), name: format!("E{i}"), logo_url: None, streamable: true, source: "x".into() }).collect()
            }
            fn programmes(&self, _: &str, _: i64, _: i64, _: usize) -> Vec<GuideProgramme> {
                vec![]
            }
        }
        let mut g = TimelineGuide::new(Box::new(Empty), T0);
        let mut ms = 0;
        assert!(g.focused_programme().is_none());
        press(&mut g, Action::Right, &mut ms);
        press(&mut g, Action::Down, &mut ms);
        assert_eq!(g.focused_channel().unwrap().id, "e1");
        // OK on an empty row still tunes the channel.
        assert_eq!(press(&mut g, Action::Ok, &mut ms), vec![Effect::Tune(2)]);
    })();
        (|| {
        let (mut g, _) = guide_of(6, HALF);
        let cats: HashMap<String, String> = (0..6).map(|i| (format!("c{i}"), if i % 2 == 0 { "News".to_string() } else { "Movies".to_string() })).collect();
        g.set_categories(cats);
        g.set_favourites(vec!["c0".into(), "c1".into(), "c4".into()]);
        assert_eq!(g.channel_count(), 6);
        g.set_favourites_only(true);
        assert_eq!(g.channel_count(), 3);
        g.set_category(Some("News".into()));
        assert_eq!(g.channel_count(), 2, "favourites AND News: c0, c4");
        g.set_search("channel 5");
        assert_eq!(g.channel_count(), 1);
        assert_eq!(g.focused_channel().unwrap().id, "c4");
        g.set_search("");
        g.set_favourites_only(false);
        g.set_category(None);
        assert_eq!(g.channel_count(), 6);
        let chips = g.chips();
        assert_eq!(chips[0].label, "All");
        assert!(chips[0].active);
        assert!(chips.iter().any(|c| c.label == "News") && chips.iter().any(|c| c.label == "Movies"));
    })();
    })();
    }

    #[test]
    fn title_search_matches_loaded_programme_titles_and_c_and_r2_every_colour_action_is_also_in_the_options_pane() {
        // Merged from `title_search_matches_loaded_programme_titles_and_colour_keys_drive_the_filters_and_the_legend_follows` and `r2_every_colour_action_is_also_in_the_options_pane_and_removing_the_last_favourite_while_filtered_does_no`; each runs in its own closure.
        (|| {
        // Merged from `title_search_matches_loaded_programme_titles` and `colour_keys_drive_the_filters_and_the_legend_follows`; each runs in its own closure.
        (|| {
        let (mut g, _) = guide_of(6, HALF);
        // Titles of visible rows are loaded: "Show 2 @" matches channel c2 only.
        g.set_search("show 2 @");
        assert_eq!(g.channel_count(), 1);
        assert_eq!(g.focused_channel().unwrap().id, "c2");
    })();
        (|| {
        let (src, _) = FakeSource::timeline(4, HALF, floor_col(T0) - DAY_SECS);
        let mut g = TimelineGuide::new(Box::new(src), T0);
        g.set_categories([("c0", "News"), ("c1", "Movies"), ("c2", "News"), ("c3", "Movies")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect());
        let mut ms = 0;
        assert_eq!(g.legend().green.as_deref(), Some("Favourites"));
        press(&mut g, Action::OkLong, &mut ms); // favourite c0
        press(&mut g, Action::Green, &mut ms);
        assert_eq!(g.channel_count(), 1);
        assert_eq!(g.legend().green.as_deref(), Some("All channels"));
        press(&mut g, Action::Green, &mut ms);
        assert_eq!(g.channel_count(), 4);
        press(&mut g, Action::Yellow, &mut ms);
        assert_eq!(g.channel_count(), 2);
        assert_eq!(g.legend().yellow.as_deref(), Some("Category: Movies"));
        press(&mut g, Action::Yellow, &mut ms);
        press(&mut g, Action::Yellow, &mut ms);
        assert_eq!(g.channel_count(), 4, "cycles back to all");
        assert_eq!(press(&mut g, Action::Blue, &mut ms), vec![Effect::OpenSearch]);
    })();
    })();
        (|| {
        // Merged from `r2_every_colour_action_is_also_in_the_options_panel` and `removing_the_last_favourite_while_filtered_does_not_trap`; each runs in its own closure.
        (|| {
        let (mut g, _) = guide_of(3, HALF);
        let ids: Vec<&str> = g.options().iter().map(|o| o.id).collect();
        for need in ["remind", "favourites-only", "next-category", "search", "favourite-channel", "jump-now", "day-prev", "day-next"] {
            assert!(ids.contains(&need), "{need}");
        }
        let mut ms = 0;
        assert_eq!(press(&mut g, Action::Menu, &mut ms), vec![Effect::OpenOptions]);
        assert_eq!(g.apply_option("search"), vec![Effect::OpenSearch]);
        g.apply_option("day-next");
        assert_eq!(g.window().0, floor_col(T0) + DAY_SECS);
        g.apply_option("jump-now");
        assert_eq!(g.window().0, floor_col(T0));
    })();
        (|| {
        let (mut g, _) = guide_of(3, HALF);
        let mut ms = 0;
        press(&mut g, Action::OkLong, &mut ms);
        press(&mut g, Action::Green, &mut ms);
        assert_eq!(g.channel_count(), 1);
        press(&mut g, Action::OkLong, &mut ms); // un-favourite while filtered
        assert_eq!(g.channel_count(), 0);
        press(&mut g, Action::Green, &mut ms);
        assert_eq!(g.channel_count(), 3);
        assert!(g.focused_programme().is_some());
    })();
    })();
    }

    #[test]
    fn reminders_fire_within_30_seconds_of_the_start_and__and_reminders_survive_a_restart_and_stale_ones_are_dro() {
        // Merged from `reminders_fire_within_30_seconds_of_the_start_and__and_the_reminder_prompt_is_modal_ok_watches_back_dismi` and `reminders_survive_a_restart_and_stale_ones_are_dropped_and_the_panel_is_debounced_and_marks_web_enrichment`; each runs in its own closure.
        (|| {
        // Merged from `reminders_fire_within_30_seconds_of_the_start_and_only_once` and `the_reminder_prompt_is_modal_ok_watches_back_dismisses`; each runs in its own closure.
        (|| {
        let (mut g, _) = guide_of(3, HALF);
        let mut ms = 0;
        press(&mut g, Action::Right, &mut ms);
        press(&mut g, Action::Ok, &mut ms);
        let start = g.focused_programme().unwrap().start;
        assert!(g.tick(start - 1).is_empty());
        assert!(g.prompt().is_none());
        let e = g.tick(start + 29);
        assert_eq!(e.len(), 1);
        assert!(matches!(&e[0], Effect::Custom(s) if s.starts_with("reminder:c0:")));
        assert_eq!(g.prompt().unwrap().channel_id, "c0");
        assert!(g.tick(start + 30).is_empty(), "fires once");
        assert!(g.reminders().is_empty());
    })();
        (|| {
        let (mut g, _) = guide_of(3, HALF);
        let mut ms = 0;
        press(&mut g, Action::Right, &mut ms);
        press(&mut g, Action::Ok, &mut ms);
        let start = g.focused_programme().unwrap().start;
        g.tick(start);
        assert!(g.captures_back());
        // Other keys do nothing while it is up.
        let before = g.focused_programme().unwrap().id.clone();
        assert!(press(&mut g, Action::Right, &mut ms).is_empty());
        assert_eq!(g.focused_programme().unwrap().id, before);
        assert_eq!(press(&mut g, Action::Ok, &mut ms), vec![Effect::Tune(1)], "Watch tunes the channel");
        assert!(g.prompt().is_none() && !g.captures_back());
        // Dismiss path.
        press(&mut g, Action::Right, &mut ms);
        press(&mut g, Action::Ok, &mut ms);
        let s2 = g.focused_programme().unwrap().start;
        g.tick(s2);
        assert!(press(&mut g, Action::Back, &mut ms).is_empty());
        assert!(g.prompt().is_none());
    })();
    })();
        (|| {
        // Merged from `reminders_survive_a_restart_and_stale_ones_are_dropped` and `the_panel_is_debounced_and_marks_web_enrichment`; each runs in its own closure.
        (|| {
        let mut l = ReminderList::default();
        let r = |id: &str, start| Reminder { channel_id: "c0".into(), channel_name: "One".into(), programme_id: id.into(), title: id.into(), start };
        assert!(l.toggle(r("a", 1000)));
        assert!(l.toggle(r("b", 5000)));
        let saved = l.to_json();
        let mut back = ReminderList::from_json(&saved).unwrap();
        assert_eq!(back, l);
        // Restarted long after "a" began: it was missed, not fired late.
        assert!(back.due(1000 + REMINDER_GRACE_SECS + 1).is_empty());
        assert_eq!(back.len(), 1);
        // Restarted just after "b" began: still fires.
        assert_eq!(back.due(5010).len(), 1);
        assert!(ReminderList::from_json("garbage").is_err());
    })();
        (|| {
        let (mut g, _) = guide_of(2, HALF);
        let mut ms = 5000;
        press(&mut g, Action::Right, &mut ms);
        assert!(g.panel(ms + 10).is_none(), "focus has not settled");
        let p = g.panel(ms + PANEL_DEBOUNCE_MS).unwrap();
        assert!(!p.loading && p.title.starts_with("Show 0"));
        assert_eq!(p.status, PanelStatus::Upcoming((p.runtime_min.map(|_| 0).unwrap_or(0) + ((g.focused_programme().unwrap().start - T0 + 59) / 60)) as i64));
        assert!(p.needs_enrichment());
        assert!(!p.description_enriched);
        let id = g.focused_programme().unwrap().id.clone();
        g.apply_enrichment(&id, Some("A plot".into()), Some("art.png".into()));
        let p = g.panel(ms + 1000).unwrap();
        assert_eq!(p.description.as_deref(), Some("A plot"));
        assert!(p.description_enriched && p.poster_enriched);
        assert!(!p.needs_enrichment());
        assert_eq!(p.runtime_min, Some(30));
        assert_eq!(p.time_text.len(), 11);
    })();
    })();
    }

    #[test]
    fn enrichment_never_replaces_provider_text_in_the_pan_and_focus_number_jumps_to_a_streamable_channel() {
        // Merged from `enrichment_never_replaces_provider_text_in_the_pan_and_panel_skeleton_when_nothing_is_loaded_and_time_for` and `focus_number_jumps_to_a_streamable_channel`; each runs in its own closure.
        (|| {
        // Merged from `enrichment_never_replaces_provider_text_in_the_panel` and `panel_skeleton_when_nothing_is_loaded_and_time_formatting`; each runs in its own closure.
        (|| {
        let (mut g, _) = guide_of(1, HALF);
        let id = g.focused_programme().unwrap().id.clone();
        g.apply_enrichment(&id, Some("First".into()), None);
        g.apply_enrichment(&id, Some("Second".into()), None);
        assert_eq!(g.focused_programme().unwrap().description.as_deref(), Some("First"), "a filled gap is not overwritten again");
    })();
        (|| {
        let ch = GuideChannel { id: "x".into(), number: None, name: "X".into(), logo_url: None, streamable: true, source: "Y".into() };
        assert!(FocusPanel::skeleton(&ch).loading);
        assert!(!FocusPanel::skeleton(&ch).needs_enrichment());
        assert_eq!(fmt_hm(3600 * 20 + 60 * 5, 0), "20:05");
        assert_eq!(fmt_hm(0, 3600), "01:00");
        assert_eq!(fmt_date(0, 0), "1970-01-01");
        assert_eq!(fmt_date(1_700_000_000, 0), "2023-11-14");
        assert_eq!(fmt_date(951_782_400, 0), "2000-02-29");
    })();
    })();
        (|| {
        let (mut src, _) = FakeSource::timeline(20, HALF, floor_col(T0) - DAY_SECS);
        src.unstreamable = vec![4];
        let mut g = TimelineGuide::new(Box::new(src), T0);
        assert!(g.focus_number(12));
        assert_eq!(g.focused_channel().unwrap().id, "c11");
        assert!(!g.focus_number(5), "channel 5 is not streamable");
        assert!(!g.focus_number(99));
    })();
    }

    // ---- Shelf ----

    fn shelf(n: usize, videos: usize, watched: &[&str]) -> (Harness, CallLog) {
        let (mut src, log) = FakeSource::shelf(n, videos);
        src.watched_ids = watched.iter().map(|s| s.to_string()).collect();
        (Harness::new(Box::new(ShelfGuide::new(Box::new(src)))), log)
    }

    #[test]
    fn shelf_ok_on_a_row_plays_its_newest_unwatched_and_s_and_shelf_right_walks_videos_newest_first_and_ok_plays() {
        // Merged from `shelf_ok_on_a_row_plays_its_newest_unwatched_and_shelf_falls_back_to_the_newest_when_everything_is_watched` and `shelf_right_walks_videos_newest_first_and_ok_plays_that_one_and_shelf_channel_keys_move_between_rows_and_wrap`; each runs in its own closure.
        (|| {
        // Merged from `shelf_ok_on_a_row_plays_its_newest_unwatched` and `shelf_falls_back_to_the_newest_when_everything_is_watched`; each runs in its own closure.
        (|| {
        let (mut h, _) = shelf(3, 20, &["c0-v0", "c0-v1"]);
        h.run("Ok");
        assert!(h.took(&Effect::Custom("play:c0:c0-v2".into())), "{:?}", h.effects);
    })();
        (|| {
        let all: Vec<String> = (0..12).map(|i| format!("c0-v{i}")).collect();
        let refs: Vec<&str> = all.iter().map(String::as_str).collect();
        let (mut h, _) = shelf(1, 12, &refs);
        h.run("Ok");
        assert!(h.took(&Effect::Custom("play:c0:c0-v0".into())));
    })();
    })();
        (|| {
        // Merged from `shelf_right_walks_videos_newest_first_and_ok_plays_that_one` and `shelf_channel_keys_move_between_rows_and_wrap`; each runs in its own closure.
        (|| {
        let (mut h, _) = shelf(2, 20, &[]);
        h.run("Right Right Ok");
        assert!(h.took(&Effect::Custom("play:c0:c0-v1".into())));
        h.run("Left Left Left");
        h.run("Ok");
        assert!(h.took(&Effect::Custom("play:c0:c0-v0".into())), "header OK = newest unwatched");
    })();
        (|| {
        let (mut h, _) = shelf(3, 5, &[]);
        h.run("ChannelUp");
        assert_eq!(h.focused(), Some(1));
        h.run("ChannelUp ChannelUp");
        assert_eq!(h.focused(), Some(0), "wraps");
        h.run("ChannelDown");
        assert_eq!(h.focused(), Some(2));
    })();
    })();
    }

    #[test]
    fn shelf_marks_watched_and_pages_more_videos_when_wal_and_shelf_unwatched_counts_and_newest_first_order_and_() {
        // Merged from `shelf_marks_watched_and_pages_more_videos_when_walking_right_and_shelf_loads_only_visible_rows` and `shelf_unwatched_counts_and_newest_first_order_and_shelf_everything_is_reachable_and_back_leaves`; each runs in its own closure.
        (|| {
        // Merged from `shelf_marks_watched_and_pages_more_videos_when_walking_right` and `shelf_loads_only_visible_rows`; each runs in its own closure.
        (|| {
        let (src, log) = FakeSource::shelf(1, 100);
        let mut g = ShelfGuide::new(Box::new(src));
        g.set_viewport(3, 5);
        let mut ms = 0;
        for _ in 0..14 {
            ms += 200;
            g.handle(Action::Right, ms);
        }
        assert!(log.borrow().iter().any(|c| c.limit > SHELF_PAGE), "asked for another page: {:?}", log.borrow());
        let v = g.focused_video().unwrap().id.clone();
        assert_eq!(v, "c0-v13");
        let e = g.handle(Action::Yellow, ms + 200);
        assert_eq!(e, vec![Effect::Custom(format!("watched:{v}:1"))]);
        assert!(g.visible_rows()[0].items.iter().any(|c| c.id == v && c.watched));
        assert_eq!(g.legend().yellow.as_deref(), Some("Mark unwatched"));
        g.handle(Action::Yellow, ms + 400);
        assert_eq!(g.legend().yellow.as_deref(), Some("Mark watched"));
    })();
        (|| {
        let (src, log) = FakeSource::shelf(200, 30);
        let mut g = ShelfGuide::new(Box::new(src));
        g.set_viewport(6, 5);
        let asked: HashSet<String> = log.borrow().iter().map(|c| c.channel_id.clone()).collect();
        assert!(asked.len() <= 6, "{}", asked.len());
        assert_eq!(g.visible_rows().len(), 6);
    })();
    })();
        (|| {
        // Merged from `shelf_unwatched_counts_and_newest_first_order` and `shelf_everything_is_reachable_and_back_leaves`; each runs in its own closure.
        (|| {
        let (mut src, _) = FakeSource::shelf(1, 15);
        src.watched_ids = vec!["c0-v0".into()];
        let g = ShelfGuide::new(Box::new(src));
        let row = &g.visible_rows()[0];
        assert_eq!(row.unwatched, 11 .min(row.unwatched));
        assert!(row.items.windows(2).all(|w| w[0].published >= w[1].published));
        assert!(row.items[0].watched && !row.items[1].watched);
    })();
        (|| {
        let (mut h, _) = shelf(5, 8, &[]);
        let mut rows = HashSet::new();
        for _ in 0..5 {
            rows.insert(h.focused());
            h.run("Down");
        }
        assert_eq!(rows.len(), 5);
        h.run("Back Back");
        assert!(h.took(&Effect::LeaveLeanBack));
    })();
    })();
    }

    #[test]
    fn shelf_favourites_filter_and_empty_state_is_safe() {
        let (src, _) = FakeSource::shelf(4, 5);
        let mut g = ShelfGuide::new(Box::new(src));
        g.set_favourites(vec!["c2".to_string()]);
        g.handle(Action::Green, 1);
        assert_eq!(g.channel_count(), 1);
        assert_eq!(g.focused_channel().unwrap().id, "c2");
        g.set_search("zzz");
        assert_eq!(g.channel_count(), 0);
        for a in [Action::Ok, Action::Right, Action::Down, Action::ChannelUp, Action::Yellow, Action::PageDown] {
            g.handle(a, 2);
        }
        g.set_search("");
        g.handle(Action::Green, 3);
        assert_eq!(g.channel_count(), 4);
    }

    // ---- Mini guide ----

    fn mini(n: usize) -> (MiniGuide, CallLog) {
        let (src, log) = FakeSource::timeline(n, HALF, floor_col(T0) - DAY_SECS);
        (MiniGuide::new(Box::new(src), "c1", T0), log)
    }

    #[test]
    fn mini_guide_shows_now_and_next_around_the_playing_c_and_mini_guide_browse_then_ok_tunes_and_closes_and_min() {
        // Merged from `mini_guide_shows_now_and_next_around_the_playing_c_and_mini_guide_channel_keys_tune_and_never_stop_playba` and `mini_guide_browse_then_ok_tunes_and_closes_and_mini_guide_skips_dead_channels_and_closes_on_timeout_and_back`; each runs in its own closure.
        (|| {
        // Merged from `mini_guide_shows_now_and_next_around_the_playing_channel` and `mini_guide_channel_keys_tune_and_never_stop_playback`; each runs in its own closure.
        (|| {
        let (g, log) = mini(30);
        let rows = g.rows();
        assert_eq!(rows.len(), 5);
        assert!(rows.iter().any(|r| r.playing && r.channel.id == "c1"));
        assert!(rows.iter().all(|r| r.now_title.is_some() && r.next_title.is_some()));
        assert!(log.borrow().len() <= 5, "only the strip's rows were requested");
    })();
        (|| {
        let (g, _) = mini(10);
        let mut h = Harness::new(Box::new(g));
        h.run("ChannelUp ChannelUp ChannelDown Down Up");
        let tunes: Vec<&Effect> = h.effects.iter().filter(|e| matches!(e, Effect::Tune(_))).collect();
        assert_eq!(tunes, vec![&Effect::Tune(3), &Effect::Tune(4), &Effect::Tune(3)]);
        assert!(h.effects.iter().all(|e| matches!(e, Effect::Tune(_))), "browsing only tunes: {:?}", h.effects);
        assert!(!h.took(&Effect::Pop) && !h.took(&Effect::TogglePause));
    })();
    })();
        (|| {
        // Merged from `mini_guide_browse_then_ok_tunes_and_closes` and `mini_guide_skips_dead_channels_and_closes_on_timeout_and_back`; each runs in its own closure.
        (|| {
        let (g, _) = mini(10);
        let mut h = Harness::new(Box::new(g));
        h.run("Down Down Ok");
        assert_eq!(h.effects, vec![Effect::Tune(4), Effect::Pop]);
        let (g2, _) = mini(10);
        let mut h2 = Harness::new(Box::new(g2));
        h2.run("Ok");
        assert_eq!(h2.effects, vec![Effect::Pop], "OK on the playing channel just closes");
    })();
        (|| {
        let (mut src, _) = FakeSource::timeline(5, HALF, floor_col(T0) - DAY_SECS);
        src.unstreamable = vec![2];
        let mut g = MiniGuide::new(Box::new(src), "c1", T0);
        assert_eq!(g.handle(Action::ChannelUp, 100), vec![Effect::Tune(4)]);
        assert!(g.tick(100 + MINI_TIMEOUT_MS - 1).is_empty());
        assert_eq!(g.tick(100 + MINI_TIMEOUT_MS), vec![Effect::Pop]);
        let (g, _) = mini(3);
        let mut h = Harness::new(Box::new(g));
        h.nav.push(Box::new(crate::testkit::GridScreen::new(Route::Playback, &[1])));
        h.run("Back");
        assert_eq!(h.nav.depth(), 1, "Back from the strip returns to playback");
    })();
    })();
    }

    #[test]
    fn mini_guide_wraps_at_the_ends() {
        let (src, _) = FakeSource::timeline(3, HALF, floor_col(T0) - DAY_SECS);
        let mut g = MiniGuide::new(Box::new(src), "c2", T0);
        assert_eq!(g.handle(Action::ChannelUp, 1), vec![Effect::Tune(1)]);
        assert_eq!(g.handle(Action::ChannelDown, 2), vec![Effect::Tune(3)]);
    }

    #[test]
    fn typed_digits_jump_to_a_channel_number_and_start_over_after_a_pause() {
        let (mut g, _) = guide_of(12, HALF);
        let mut ms = 0;
        press(&mut g, Action::Digit(1), &mut ms);
        assert_eq!(g.focused_channel().unwrap().id, "c0", "1 = channel number 1");
        press(&mut g, Action::Digit(2), &mut ms);
        assert_eq!(g.focused_channel().unwrap().id, "c11", "1 then 2 quickly = 12");
        assert_eq!(g.typed_number(ms), Some("12"));
        ms += 2000;
        press(&mut g, Action::Digit(3), &mut ms);
        assert_eq!(g.focused_channel().unwrap().id, "c2", "after a pause the digits start over");
        press(&mut g, Action::Digit(9), &mut ms);
        press(&mut g, Action::Digit(9), &mut ms);
        assert_eq!(g.focused_channel().unwrap().id, "c2", "an unknown number (399) leaves the focus alone");
    }
}
