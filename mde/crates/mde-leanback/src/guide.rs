//! The channel guide contract (W831) and the channel-stepping rules (W862, W863).
//!
//! One guide component serves three sources through [`GuideSource`]: Pluto and Jellyfin Live TV use
//! the **Timeline** layout (a time grid); YouTube subscriptions use the **Shelf** layout (a row of
//! newest videos per channel).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideLayout {
    /// Time grid: programmes have start/end times.
    Timeline,
    /// Channel rows of items ordered newest first; there is no schedule.
    Shelf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideChannel {
    /// Stable id inside its source (Pluto channel id, YouTube channel id, Jellyfin id).
    pub id: String,
    /// The number shown and typed. Timeline sources have real numbers; Shelf sources use list
    /// position (1-based).
    pub number: Option<u32>,
    pub name: String,
    pub logo_url: Option<String>,
    /// False for channels that cannot be tuned (Pluto channels without a stitched stream). They stay
    /// listed but Channel Up/Down and number entry skip them.
    pub streamable: bool,
    /// Source badge (e.g. "Pluto", "YouTube", "Jellyfin").
    pub source: String,
}

/// Where a field's text came from, so web enrichment never overwrites provider data (W849).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Provenance {
    #[default]
    Provider,
    Web,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Badges {
    pub new: bool,
    pub live: bool,
    pub hd: bool,
    pub repeat: bool,
    /// The same film is on the household's own server (a local copy is available).
    #[serde(default)]
    pub local: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideProgramme {
    pub id: String,
    pub title: String,
    /// Unix seconds. For Shelf items `start` is the publish time and `end` equals `start`.
    pub start: i64,
    pub end: i64,
    pub description: Option<String>,
    pub description_from: Provenance,
    pub poster_url: Option<String>,
    pub poster_from: Provenance,
    pub badges: Badges,
    /// Shelf only: already watched (from the imported history).
    pub watched: bool,
}

impl GuideProgramme {
    /// 0.0–1.0 elapsed fraction at `now` (0 before, 1 after).
    pub fn progress(&self, now: i64) -> f32 {
        if self.end <= self.start {
            return 0.0;
        }
        ((now - self.start) as f32 / (self.end - self.start) as f32).clamp(0.0, 1.0)
    }

    /// "Starting soon" tint: begins within `window_secs` and has not started.
    pub fn starting_soon(&self, now: i64, window_secs: i64) -> bool {
        self.start > now && self.start - now <= window_secs
    }
}

pub trait GuideSource {
    fn layout(&self) -> GuideLayout;
    fn name(&self) -> &str;
    fn channels(&self) -> Vec<GuideChannel>;
    /// Programmes for one channel overlapping `[from, to)` (Timeline), or its newest `limit` items
    /// (Shelf, where the time window is ignored). Loaded lazily for visible rows only (W857).
    fn programmes(&self, channel_id: &str, from: i64, to: i64, limit: usize) -> Vec<GuideProgramme>;
}

/// The next/previous *streamable* channel, wrapping at the ends. `current` is an index into
/// `channels`. Returns `None` when no channel is streamable.
pub fn step_channel(channels: &[GuideChannel], current: usize, delta: i32) -> Option<usize> {
    let n = channels.len();
    if n == 0 || delta == 0 {
        return None;
    }
    let dir: i64 = if delta > 0 { 1 } else { -1 };
    let mut idx = current as i64;
    for _ in 0..n {
        idx = (idx + dir).rem_euclid(n as i64);
        if channels[idx as usize].streamable {
            return Some(idx as usize);
        }
    }
    None
}

/// Index of the streamable channel with this number.
pub fn find_by_number(channels: &[GuideChannel], number: u32) -> Option<usize> {
    channels.iter().position(|c| c.number == Some(number) && c.streamable)
}

/// The programme airing at `now` and the one after it, for a channel's list (sorted by start).
pub fn now_next(programmes: &[GuideProgramme], now: i64) -> (Option<&GuideProgramme>, Option<&GuideProgramme>) {
    let now_i = programmes.iter().position(|p| p.start <= now && now < p.end);
    match now_i {
        Some(i) => (programmes.get(i), programmes.get(i + 1)),
        None => (None, programmes.iter().find(|p| p.start > now)),
    }
}

/// Merge web enrichment into a provider programme without overwriting anything the provider gave.
pub fn enrich(mut p: GuideProgramme, description: Option<String>, poster_url: Option<String>) -> GuideProgramme {
    if p.description.as_deref().map(str::trim).unwrap_or("").is_empty() {
        if let Some(d) = description.filter(|d| !d.trim().is_empty()) {
            p.description = Some(d);
            p.description_from = Provenance::Web;
        }
    }
    if p.poster_url.is_none() {
        if let Some(u) = poster_url {
            p.poster_url = Some(u);
            p.poster_from = Provenance::Web;
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(id: &str, n: u32, ok: bool) -> GuideChannel {
        GuideChannel { id: id.into(), number: Some(n), name: id.into(), logo_url: None, streamable: ok, source: "Pluto".into() }
    }

    fn prog(id: &str, start: i64, end: i64) -> GuideProgramme {
        GuideProgramme { id: id.into(), title: id.into(), start, end, description: None, description_from: Provenance::Provider, poster_url: None, poster_from: Provenance::Provider, badges: Badges::default(), watched: false }
    }

    #[test]
    fn channel_up_wraps_to_the_first_and_unstreamable_cha_and_nothing_streamable_means_no_step_and_a_single_stre() {
        // Merged from `channel_up_wraps_to_the_first_and_unstreamable_channels_are_never_tuned` and `nothing_streamable_means_no_step_and_a_single_streamable_channel_steps_to_itself`; each runs in its own closure.
        (|| {
        // Merged from `channel_up_wraps_to_the_first` and `unstreamable_channels_are_never_tuned`; each runs in its own closure.
        (|| {
        let c = [ch("a", 1, true), ch("b", 2, true), ch("c", 3, true)];
        assert_eq!(step_channel(&c, 2, 1), Some(0));
        assert_eq!(step_channel(&c, 0, -1), Some(2));
        assert_eq!(step_channel(&c, 0, 1), Some(1));
    })();
        (|| {
        let c = [ch("a", 1, true), ch("b", 2, false), ch("c", 3, false), ch("d", 4, true)];
        assert_eq!(step_channel(&c, 0, 1), Some(3), "skips two dead channels");
        assert_eq!(step_channel(&c, 3, 1), Some(0));
        assert_eq!(step_channel(&c, 0, -1), Some(3));
    })();
    })();
        (|| {
        // Merged from `nothing_streamable_means_no_step` and `a_single_streamable_channel_steps_to_itself`; each runs in its own closure.
        (|| {
        let c = [ch("a", 1, false), ch("b", 2, false)];
        assert_eq!(step_channel(&c, 0, 1), None);
        assert_eq!(step_channel(&[], 0, 1), None);
    })();
        (|| {
        let c = [ch("a", 1, true)];
        assert_eq!(step_channel(&c, 0, 1), Some(0));
    })();
    })();
    }

    #[test]
    fn number_lookup_skips_unstreamable_and_now_and_next_and_progress_and_starting_soon_and_enrichment_never_ov() {
        // Merged from `number_lookup_skips_unstreamable_and_now_and_next` and `progress_and_starting_soon_and_enrichment_never_overwrites_provider_data`; each runs in its own closure.
        (|| {
        // Merged from `number_lookup_skips_unstreamable` and `now_and_next`; each runs in its own closure.
        (|| {
        let c = [ch("a", 12, false), ch("b", 13, true)];
        assert_eq!(find_by_number(&c, 12), None);
        assert_eq!(find_by_number(&c, 13), Some(1));
        assert_eq!(find_by_number(&c, 99), None);
    })();
        (|| {
        let p = [prog("a", 0, 100), prog("b", 100, 200), prog("c", 200, 300)];
        let (n, x) = now_next(&p, 150);
        assert_eq!((n.unwrap().id.as_str(), x.unwrap().id.as_str()), ("b", "c"));
        let (n, x) = now_next(&p, 250);
        assert_eq!((n.unwrap().id.as_str(), x), ("c", None));
        let (n, x) = now_next(&p, -5);
        assert_eq!((n, x.unwrap().id.as_str()), (None, "a"));
    })();
    })();
        (|| {
        // Merged from `progress_and_starting_soon` and `enrichment_never_overwrites_provider_data`; each runs in its own closure.
        (|| {
        let p = prog("a", 100, 200);
        assert_eq!(p.progress(150), 0.5);
        assert_eq!(p.progress(50), 0.0);
        assert_eq!(p.progress(500), 1.0);
        assert!(p.starting_soon(50, 60));
        assert!(!p.starting_soon(10, 60));
        assert!(!p.starting_soon(150, 60), "already started");
    })();
        (|| {
        let mut p = prog("a", 0, 10);
        p.description = Some("From Pluto".into());
        p.poster_url = Some("pluto.png".into());
        let e = enrich(p, Some("From the web".into()), Some("web.png".into()));
        assert_eq!(e.description.as_deref(), Some("From Pluto"));
        assert_eq!(e.poster_url.as_deref(), Some("pluto.png"));
        assert_eq!(e.description_from, Provenance::Provider);
    })();
    })();
    }

    #[test]
    fn enrichment_fills_gaps_and_marks_them_as_web() {
        let p = prog("a", 0, 10);
        let e = enrich(p, Some("A plot".into()), Some("web.png".into()));
        assert_eq!(e.description.as_deref(), Some("A plot"));
        assert_eq!(e.description_from, Provenance::Web);
        assert_eq!(e.poster_from, Provenance::Web);
        let blank = enrich(prog("b", 0, 10), Some("   ".into()), None);
        assert!(blank.description.is_none(), "blank web text is ignored");
    }
}
