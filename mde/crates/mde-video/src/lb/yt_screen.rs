//! The YouTube screen on the TV (owner's design, 2026-12-02): television-style rows of big thumbnail cards.
//!
//! Rows, top to bottom: **LIVE** (when any subscription is broadcasting), **New from your subscriptions**, **Continue
//! watching**, **Watch later**, then one row per channel that has videos, the channel with the newest video first. Shorts
//! are hidden, watched videos are dimmed with a check mark. Colour keys: Red Watch later, Green Search, Yellow Mark
//! watched, Blue Channels (jumps to the first channel row). Menu jumps to that card's channel row; Info likes the video (W810, only when switched on). Pure: [`plan`] decides
//! the rows from data, [`YouTubeScreen`] is the focus model; the GTK view only draws what these say.

use super::home::Tile;
use crate::ytfeed::Entry;
use crate::ytlater::Saved;
use leanback::focus::{Dir, FocusGraph, NodeId, Rect};
use leanback::screen::{Effect, Legend, Route, Screen};
use leanback::Action;
use std::collections::HashSet;

pub const NEW_ROW_LIMIT: usize = 20;
pub const CONTINUE_LIMIT: usize = 12;
pub const CHANNEL_ROWS: usize = 40;
pub const CHANNEL_ROW_LIMIT: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Live,
    New,
    Continue,
    Later,
    Channel,
}

/// One video in a planned row.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedVideo {
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub channel_id: String,
    pub published: i64,
    pub watched: bool,
    /// 0.0-1.0 when partly watched.
    pub progress: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedRow {
    pub kind: RowKind,
    pub title: String,
    /// Set on channel rows so the view can load a cached avatar (W1218).
    pub channel_id: Option<String>,
    pub videos: Vec<PlannedVideo>,
}

fn video(e: &Entry, watched: &HashSet<String>, progress: Option<f32>) -> PlannedVideo {
    PlannedVideo { video_id: e.video_id.clone(), title: e.title.clone(), channel: e.channel.clone(), channel_id: e.channel_id.clone(), published: e.published, watched: watched.contains(&e.video_id), progress }
}

/// Decide the rows. `in_progress` is `(video id, fraction, when)` from the resume store, `later` the Watch-later list.
pub fn plan(entries: &[Entry], watched: &HashSet<String>, in_progress: &[(String, f32, i64)], later: &[Saved]) -> Vec<PlannedRow> {
    let shown: Vec<&Entry> = entries.iter().filter(|e| !e.short).collect();
    let mut newest_first = shown.clone();
    newest_first.sort_by(|a, b| b.published.cmp(&a.published).then_with(|| a.video_id.cmp(&b.video_id)));
    let mut rows = Vec::new();

    let live: Vec<PlannedVideo> = newest_first.iter().filter(|e| e.live).map(|e| video(e, watched, None)).collect();
    if !live.is_empty() {
        rows.push(PlannedRow { kind: RowKind::Live, title: "LIVE".into(), channel_id: None, videos: live });
    }

    let new: Vec<PlannedVideo> = newest_first.iter().filter(|e| !e.live && !watched.contains(&e.video_id)).take(NEW_ROW_LIMIT).map(|e| video(e, watched, None)).collect();
    if !new.is_empty() {
        rows.push(PlannedRow { kind: RowKind::New, title: "New from your subscriptions".into(), channel_id: None, videos: new });
    }

    // Continue watching: only videos we still know about (the feed carries their title and channel).
    let cont: Vec<PlannedVideo> = in_progress
        .iter()
        .filter_map(|(id, frac, _)| shown.iter().find(|e| &e.video_id == id).map(|e| video(e, watched, Some(*frac))))
        .take(CONTINUE_LIMIT)
        .collect();
    if !cont.is_empty() {
        rows.push(PlannedRow { kind: RowKind::Continue, title: "Continue watching".into(), channel_id: None, videos: cont });
    }

    if !later.is_empty() {
        let l: Vec<PlannedVideo> = later
            .iter()
            .map(|s| PlannedVideo { video_id: s.video_id.clone(), title: s.title.clone(), channel: s.channel.clone(), channel_id: s.channel_id.clone(), published: s.published, watched: watched.contains(&s.video_id), progress: None })
            .collect();
        rows.push(PlannedRow { kind: RowKind::Later, title: "Watch later".into(), channel_id: None, videos: l });
    }

    // One row per channel, the channel with the newest video first.
    let mut order: Vec<&str> = Vec::new();
    for e in &newest_first {
        if !order.contains(&e.channel_id.as_str()) {
            order.push(e.channel_id.as_str());
        }
    }
    for ch in order.into_iter().take(CHANNEL_ROWS) {
        let vids: Vec<&&Entry> = newest_first.iter().filter(|e| e.channel_id == ch).take(CHANNEL_ROW_LIMIT).collect();
        let name = vids.first().map(|e| e.channel.clone()).unwrap_or_default();
        rows.push(PlannedRow { kind: RowKind::Channel, title: name, channel_id: Some(ch.to_string()), videos: vids.into_iter().map(|e| video(e, watched, None)).collect() });
    }
    rows
}

/// `5 minutes ago`, `3 hours ago`, `yesterday`, `4 days ago`, `2 weeks ago`, `3 months ago`.
pub fn time_ago(published: i64, now: i64) -> String {
    let secs = (now - published).max(0);
    let (m, h, d) = (secs / 60, secs / 3600, secs / 86_400);
    match () {
        _ if secs < 60 => "just now".into(),
        _ if h < 1 => format!("{m} minute{} ago", if m == 1 { "" } else { "s" }),
        _ if d < 1 => format!("{h} hour{} ago", if h == 1 { "" } else { "s" }),
        _ if d == 1 => "yesterday".into(),
        _ if d < 14 => format!("{d} days ago"),
        _ if d < 60 => format!("{} weeks ago", d / 7),
        _ if d < 365 => format!("{} months ago", d / 30),
        _ => format!("{} year{} ago", d / 365, if d / 365 == 1 { "" } else { "s" }),
    }
}

/// A video published within the last day is NEW.
pub fn is_new(published: i64, now: i64) -> bool {
    now - published < 86_400
}

pub struct TileRow {
    pub kind: RowKind,
    pub title: String,
    pub channel_id: Option<String>,
    pub tiles: Vec<Tile>,
}

const TILE_BASE: NodeId = 1000;
const CARD_W: i32 = 340;
const CARD_H: i32 = 230;
const GAP: i32 = 20;

pub struct YouTubeScreen {
    rows: Vec<TileRow>,
    graph: FocusGraph,
}

impl YouTubeScreen {
    pub fn new(rows: Vec<TileRow>) -> Self {
        let rows: Vec<TileRow> = rows.into_iter().filter(|r| !r.tiles.is_empty()).collect();
        let mut s = Self { rows, graph: FocusGraph::new() };
        s.rebuild();
        s
    }

    fn rebuild(&mut self) {
        let keep = self.graph.focused();
        let mut g = FocusGraph::new();
        for (r, row) in self.rows.iter().enumerate() {
            for c in 0..row.tiles.len() {
                g.add(TILE_BASE + (r * 100 + c) as NodeId, Rect::new(c as i32 * (CARD_W + GAP), r as i32 * (CARD_H + GAP), CARD_W, CARD_H));
            }
        }
        match keep {
            Some(id) if g.set_focus(id) => {}
            _ => {
                g.set_focus(TILE_BASE);
            }
        }
        self.graph = g;
    }

    /// Replace the rows when fresh data arrives; focus stays on the same card when it still exists.
    pub fn set_rows(&mut self, rows: Vec<TileRow>) {
        self.rows = rows.into_iter().filter(|r| !r.tiles.is_empty()).collect();
        self.rebuild();
    }

    pub fn rows(&self) -> &[TileRow] {
        &self.rows
    }

    pub fn graph(&self) -> &FocusGraph {
        &self.graph
    }

    fn pos(&self) -> Option<(usize, usize)> {
        let n = self.graph.focused()?.checked_sub(TILE_BASE)? as usize;
        Some((n / 100, n % 100))
    }

    pub fn focused_row(&self) -> Option<&TileRow> {
        self.rows.get(self.pos()?.0)
    }

    pub fn focused_tile(&self) -> Option<&Tile> {
        let (r, c) = self.pos()?;
        self.rows.get(r)?.tiles.get(c)
    }

    fn first_channel_row(&self) -> Option<usize> {
        self.rows.iter().position(|r| r.kind == RowKind::Channel)
    }

    /// Jump focus to the channel row that owns the focused card (W1221 Go to channel).
    fn goto_focused_channel(&mut self) -> bool {
        let name = self.focused_tile().and_then(|t| {
            t.subtitle.as_ref().map(|s| s.split(" \u{b7} ").next().unwrap_or(s).to_string()).or_else(|| {
                // Channel rows put the name in the row title; fall back to empty.
                None
            })
        });
        // When already on a Channel row, the row title is the channel.
        let name = name.or_else(|| self.focused_row().filter(|r| r.kind == RowKind::Channel).map(|r| r.title.clone()));
        let Some(name) = name.filter(|n| !n.is_empty()) else { return false };
        let Some(r) = self.rows.iter().position(|row| row.kind == RowKind::Channel && row.title == name) else { return false };
        self.graph.set_focus(TILE_BASE + (r * 100) as NodeId);
        true
    }
}

impl Screen for YouTubeScreen {
    fn route(&self) -> Route {
        Route::YouTubeGuide
    }

    fn handle(&mut self, action: Action, _now: u64) -> Vec<Effect> {
        if let Some(d) = Dir::from_action(action) {
            self.graph.move_focus(d);
            return vec![];
        }
        let key = self.focused_tile().map(Tile::key);
        match action {
            Action::Ok | Action::PlayPause | Action::Play => self.focused_tile().map(|t| vec![super::home::activate_tile(t)]).unwrap_or_default(),
            Action::Red => key.map(|k| vec![Effect::Custom(format!("ytlater:{k}"))]).unwrap_or_default(),
            Action::Yellow => key.map(|k| vec![Effect::Custom(format!("ytwatched:{k}"))]).unwrap_or_default(),
            Action::Green | Action::Search => vec![Effect::Push(Route::Search)],
            Action::Blue => {
                if let Some(r) = self.first_channel_row() {
                    self.graph.set_focus(TILE_BASE + (r * 100) as NodeId);
                }
                vec![]
            }
            // Info likes the video on your YouTube account (only when you turned that on in Settings > Apps); Menu jumps to its channel.
            Action::Info => key.map(|k| vec![Effect::Custom(format!("ytlike:{k}"))]).unwrap_or_default(),
            Action::Menu => {
                self.goto_focused_channel();
                vec![]
            }
            _ => vec![],
        }
    }

    fn legend(&self) -> Legend {
        let played = self.focused_tile().is_some_and(|t| t.played);
        let in_later = self.focused_row().is_some_and(|r| r.kind == RowKind::Later);
        Legend {
            red: Some(if in_later { "Remove from list" } else { "Watch later" }.into()),
            green: Some("Search".into()),
            yellow: Some(if played { "Mark unwatched" } else { "Mark watched" }.into()),
            blue: self.first_channel_row().map(|_| "Channels".into()),
        }
    }

    fn focused(&self) -> Option<u32> {
        self.graph.focused()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: &str, ch: &str, t: i64, short: bool) -> Entry {
        Entry { video_id: id.into(), title: format!("T {id}"), channel: format!("Chan {ch}"), channel_id: ch.into(), published: t, views: None, short, live: false }
    }
    fn live(id: &str, ch: &str, t: i64) -> Entry {
        Entry { live: true, ..e(id, ch, t, false) }
    }
    fn none() -> HashSet<String> {
        HashSet::new()
    }

    #[test]
    fn rows_are_new_then_continue_then_later_then_a_row_per_channel_newest_channel_first_and_shorts_are_hidden() {
        let entries = vec![e("a1", "A", 100, false), e("a2", "A", 300, false), e("b1", "B", 400, false), e("s1", "S", 999, true), e("c1", "C", 50, false)];
        let later = vec![Saved { video_id: "x".into(), title: "Saved".into(), channel: "X".into(), channel_id: "X".into(), at: 1, published: 5 }];
        let rows = plan(&entries, &none(), &[("a1".into(), 0.4, 10)], &later);
        let kinds: Vec<RowKind> = rows.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [RowKind::New, RowKind::Continue, RowKind::Later, RowKind::Channel, RowKind::Channel, RowKind::Channel]);
        assert_eq!(rows[0].videos.iter().map(|v| v.video_id.as_str()).collect::<Vec<_>>(), ["b1", "a2", "a1", "c1"], "newest first, the Short is not there");
        assert_eq!(rows[1].videos[0].progress, Some(0.4));
        assert_eq!(rows[3].title, "Chan B", "the channel with the newest video leads");
        assert_eq!(rows[4].videos.iter().map(|v| v.video_id.as_str()).collect::<Vec<_>>(), ["a2", "a1"]);
        assert!(!rows.iter().any(|r| r.videos.iter().any(|v| v.video_id == "s1")), "Shorts are hidden everywhere");
    }

    #[test]
    fn a_live_broadcast_gets_its_own_row_on_top_and_menu_jumps_to_that_channel() {
        let entries = vec![live("L1", "A", 500), e("a1", "A", 100, false), e("b1", "B", 200, false)];
        let rows = plan(&entries, &none(), &[], &[]);
        assert_eq!(rows[0].kind, RowKind::Live);
        assert_eq!(rows[0].videos[0].video_id, "L1");
        assert!(!rows[1].videos.iter().any(|v| v.video_id == "L1"), "LIVE videos leave the New row");
        let tiles: Vec<TileRow> = rows
            .into_iter()
            .map(|r| {
                let kind = r.kind;
                TileRow {
                    kind,
                    title: r.title,
                    channel_id: r.channel_id,
                    tiles: r
                        .videos
                        .iter()
                        .map(|v| Tile {
                            backend_id: "youtube".into(),
                            id: format!("yt:{}", v.video_id),
                            title: v.title.clone(),
                            subtitle: Some(format!("{} \u{b7} just now", v.channel)),
                            source: super::super::home::Source::YouTube,
                            art_url: None,
                            fanart_url: None,
                            summary: String::new(),
                            progress: None,
                            live: kind == RowKind::Live,
                            brands: vec![],
                            played: false,
                            is_new: false,
                        })
                        .collect(),
                }
            })
            .collect();
        let mut s = YouTubeScreen::new(tiles);
        assert_eq!(s.focused_tile().unwrap().id, "yt:L1");
        s.handle(Action::Menu, 1);
        assert_eq!(s.focused_row().unwrap().title, "Chan A", "Menu = Go to channel");
    }

    #[test]
    fn watched_videos_leave_the_new_row_but_stay_dimmed_in_their_channel_and_empty_rows_are_not_made() {
        let entries = vec![e("a1", "A", 100, false), e("a2", "A", 200, false)];
        let seen: HashSet<String> = ["a2".to_string()].into();
        let rows = plan(&entries, &seen, &[("gone".into(), 0.5, 1)], &[]);
        assert_eq!(rows[0].videos.iter().map(|v| v.video_id.as_str()).collect::<Vec<_>>(), ["a1"], "new = unwatched only");
        let chan = rows.iter().find(|r| r.kind == RowKind::Channel).unwrap();
        assert_eq!(chan.videos.len(), 2);
        assert!(chan.videos[0].watched && !chan.videos[1].watched, "a2 is watched, shown dimmed");
        assert!(!rows.iter().any(|r| r.kind == RowKind::Continue), "a resume entry the feed no longer knows is not shown");
        assert!(plan(&[], &none(), &[], &[]).is_empty());
    }

    #[test]
    fn the_channel_rows_are_limited_and_each_keeps_its_newest_videos() {
        let mut entries = Vec::new();
        for ch in 0..(CHANNEL_ROWS + 10) {
            for v in 0..(CHANNEL_ROW_LIMIT + 5) {
                entries.push(e(&format!("c{ch}v{v}"), &format!("C{ch}"), 1000 + (ch * 100 + v) as i64, false));
            }
        }
        let rows = plan(&entries, &none(), &[], &[]);
        let channels: Vec<&PlannedRow> = rows.iter().filter(|r| r.kind == RowKind::Channel).collect();
        assert_eq!(channels.len(), CHANNEL_ROWS);
        assert!(channels.iter().all(|r| r.videos.len() == CHANNEL_ROW_LIMIT));
        assert_eq!(rows[0].videos.len(), NEW_ROW_LIMIT);
    }

    #[test]
    fn time_ago_reads_like_a_person_would_say_it() {
        let now = 10_000_000;
        for (age, want) in [(10, "just now"), (60, "1 minute ago"), (3 * 60, "3 minutes ago"), (3_600, "1 hour ago"), (5 * 3_600, "5 hours ago"), (86_400 + 5, "yesterday"), (4 * 86_400, "4 days ago"), (21 * 86_400, "3 weeks ago"), (90 * 86_400, "3 months ago"), (800 * 86_400, "2 years ago"), (-50, "just now")] {
            assert_eq!(time_ago(now - age, now), want, "{age}");
        }
        assert!(is_new(now - 3_600, now) && !is_new(now - 90_000, now));
    }

    fn tile(id: &str, played: bool) -> Tile {
        Tile { backend_id: "youtube".into(), id: format!("yt:{id}"), title: id.into(), subtitle: None, source: super::super::home::Source::YouTube, art_url: None, fanart_url: None, summary: String::new(), progress: None, live: false, brands: vec![], played, is_new: false }
    }
    fn screen() -> YouTubeScreen {
        YouTubeScreen::new(vec![
            TileRow { kind: RowKind::New, title: "New".into(), channel_id: None, tiles: vec![tile("a", false), tile("b", true)] },
            TileRow { kind: RowKind::Channel, title: "Chan".into(), channel_id: Some("UCtest".into()), tiles: vec![tile("c", false)] },
            TileRow { kind: RowKind::Later, title: "Empty".into(), channel_id: None, tiles: vec![] },
        ])
    }

    #[test]
    fn the_screen_moves_between_cards_and_the_colour_keys_do_what_the_owner_chose() {
        let mut s = screen();
        assert_eq!(s.rows().len(), 2, "an empty row is dropped");
        assert_eq!(s.focused_tile().unwrap().id, "yt:a");
        s.handle(Action::Right, 0);
        assert_eq!(s.focused_tile().unwrap().id, "yt:b");
        assert_eq!(s.legend().yellow.as_deref(), Some("Mark unwatched"), "b is watched");
        s.handle(Action::Left, 1);
        assert_eq!(s.handle(Action::Ok, 2), vec![Effect::Custom("open:youtube|yt:a".into())]);
        assert_eq!(s.handle(Action::Red, 3), vec![Effect::Custom("ytlater:youtube|yt:a".into())]);
        assert_eq!(s.handle(Action::Yellow, 4), vec![Effect::Custom("ytwatched:youtube|yt:a".into())]);
        assert_eq!(s.handle(Action::Green, 5), vec![Effect::Push(Route::Search)]);
        s.handle(Action::Blue, 6);
        assert_eq!(s.focused_tile().unwrap().id, "yt:c", "Blue jumps to the first channel row");
        let l = s.legend();
        assert_eq!((l.red.as_deref(), l.green.as_deref(), l.blue.as_deref()), (Some("Watch later"), Some("Search"), Some("Channels")));
        s.handle(Action::Up, 7);
        assert_eq!(s.focused_row().unwrap().title, "New");
    }

    #[test]
    fn an_empty_screen_does_nothing_and_new_rows_keep_the_focused_card() {
        let mut s = YouTubeScreen::new(vec![]);
        for a in [Action::Ok, Action::Red, Action::Yellow, Action::Blue, Action::Down] {
            assert!(s.handle(a, 0).is_empty(), "{a:?}");
        }
        assert!(s.focused_tile().is_none());
        let mut s = screen();
        s.handle(Action::Right, 0);
        s.set_rows(vec![TileRow { kind: RowKind::New, title: "New".into(), channel_id: None, tiles: vec![tile("a", false), tile("b", true), tile("z", false)] }]);
        assert_eq!(s.focused_tile().unwrap().id, "yt:b", "fresh data does not move the focus");
    }
}
