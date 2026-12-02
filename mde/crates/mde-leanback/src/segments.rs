//! Skip intro / skip credits and the next-episode countdown (W1159). Jellyfin publishes "media segments" (intro,
//! credits, recap, preview) with start and end times; while playback is inside one, a chip offers to jump past it,
//! and when the credits start (and there is a next episode) a short countdown starts the next one. Pure: the
//! position is an argument, the player carries out the seek.

use crate::action::Action;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Intro,
    Recap,
    Credits,
    Preview,
}

impl Kind {
    fn parse(s: &str) -> Option<Kind> {
        match s {
            "Intro" => Some(Kind::Intro),
            "Recap" => Some(Kind::Recap),
            "Outro" | "Credits" => Some(Kind::Credits),
            "Preview" => Some(Kind::Preview),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Intro => "Skip intro",
            Kind::Recap => "Skip recap",
            Kind::Credits => "Skip credits",
            Kind::Preview => "Skip preview",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub kind: Kind,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Jellyfin returns times in 100 ns ticks.
const TICKS_PER_MS: u64 = 10_000;

/// `{"Items":[{"Type":"Intro","StartTicks":..,"EndTicks":..}]}`. Unknown types and empty or backwards segments are
/// dropped; the rest are sorted by start.
pub fn parse_segments(json: &str) -> Vec<Segment> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    let mut out: Vec<Segment> = v["Items"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let kind = Kind::parse(x["Type"].as_str()?)?;
                    let (s, e) = (x["StartTicks"].as_u64()? / TICKS_PER_MS, x["EndTicks"].as_u64()? / TICKS_PER_MS);
                    (e > s).then_some(Segment { kind, start_ms: s, end_ms: e })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|s| s.start_ms);
    out
}

/// The skip chip: shown while inside a segment, only for [`CHIP_MS`] after it first appears so it never sits on
/// the picture, and not in the last 2 s of the segment (too late to be worth pressing).
pub const CHIP_MS: u64 = 8_000;
const LAST_MS: u64 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkipChip {
    pub kind: Kind,
    /// Where the seek goes: the end of the segment.
    pub to_ms: u64,
}

pub fn chip_at(segments: &[Segment], pos_ms: u64) -> Option<SkipChip> {
    segments
        .iter()
        .find(|s| pos_ms >= s.start_ms && pos_ms + LAST_MS < s.end_ms && pos_ms - s.start_ms < CHIP_MS)
        .map(|s| SkipChip { kind: s.kind, to_ms: s.end_ms })
}

/// What a key does while the chip is up: OK skips, everything else carries on as normal.
pub fn skip_target(chip: Option<SkipChip>, action: Action) -> Option<u64> {
    (action == Action::Ok).then_some(chip?.to_ms)
}

/// Next-episode countdown: starts when the credits segment starts (or, with no credits segment, `fallback_ms`
/// before the end), counts [`COUNTDOWN_SECS`] seconds, and the viewer can cancel it. Only when there is a next one.
pub const COUNTDOWN_SECS: u64 = 10;
pub const FALLBACK_BEFORE_END_MS: u64 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextUp {
    Idle,
    Counting { secs_left: u64 },
    /// Time is up: start the next episode now.
    Go,
}

pub struct NextEpisode {
    start_ms: u64,
    has_next: bool,
    cancelled: bool,
}

impl NextEpisode {
    pub fn new(segments: &[Segment], duration_ms: u64, has_next: bool) -> Self {
        let start_ms = segments.iter().find(|s| s.kind == Kind::Credits).map(|s| s.start_ms).unwrap_or_else(|| duration_ms.saturating_sub(FALLBACK_BEFORE_END_MS));
        NextEpisode { start_ms, has_next, cancelled: false }
    }

    pub fn cancel(&mut self) {
        self.cancelled = true;
    }

    /// Seeking back before the countdown starts re-arms it.
    pub fn at(&mut self, pos_ms: u64) -> NextUp {
        if pos_ms < self.start_ms {
            self.cancelled = false;
            return NextUp::Idle;
        }
        if !self.has_next || self.cancelled {
            return NextUp::Idle;
        }
        let elapsed_s = (pos_ms - self.start_ms) / 1000;
        if elapsed_s >= COUNTDOWN_SECS {
            NextUp::Go
        } else {
            NextUp::Counting { secs_left: COUNTDOWN_SECS - elapsed_s }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"Items":[
      {"Type":"Credits","StartTicks":27000000000,"EndTicks":29000000000},
      {"Type":"Intro","StartTicks":300000000,"EndTicks":900000000},
      {"Type":"Commercial","StartTicks":1,"EndTicks":2},
      {"Type":"Recap","StartTicks":5,"EndTicks":5},
      {"Type":"Preview","StartTicks":900,"EndTicks":100}
    ]}"#;

    #[test]
    fn segments_parse_in_milliseconds_drop_junk_and_sort() {
        let s = parse_segments(JSON);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0], Segment { kind: Kind::Intro, start_ms: 30_000, end_ms: 90_000 });
        assert_eq!(s[1], Segment { kind: Kind::Credits, start_ms: 2_700_000, end_ms: 2_900_000 });
        assert!(parse_segments("nope").is_empty() && parse_segments("{}").is_empty());
    }

    #[test]
    fn the_chip_appears_inside_a_segment_for_a_few_seconds_only() {
        let s = parse_segments(JSON);
        assert_eq!(chip_at(&s, 29_999), None, "before the intro");
        assert_eq!(chip_at(&s, 30_000), Some(SkipChip { kind: Kind::Intro, to_ms: 90_000 }));
        assert!(chip_at(&s, 30_000 + CHIP_MS - 1).is_some());
        assert_eq!(chip_at(&s, 30_000 + CHIP_MS), None, "gone after 8 s so it never sits on the picture");
        assert_eq!(chip_at(&s, 2_700_500).map(|c| c.kind), Some(Kind::Credits));
    }

    #[test]
    fn the_chip_is_not_offered_in_the_last_two_seconds() {
        let s = [Segment { kind: Kind::Intro, start_ms: 0, end_ms: 5_000 }];
        assert!(chip_at(&s, 2_999).is_some());
        assert_eq!(chip_at(&s, 3_000), None);
    }

    #[test]
    fn only_ok_skips_and_the_label_names_what_is_skipped() {
        let c = Some(SkipChip { kind: Kind::Intro, to_ms: 90_000 });
        assert_eq!(skip_target(c, Action::Ok), Some(90_000));
        assert_eq!(skip_target(c, Action::Right), None);
        assert_eq!(skip_target(None, Action::Ok), None);
        assert_eq!(Kind::Credits.label(), "Skip credits");
    }

    #[test]
    fn the_next_episode_countdown_starts_at_the_credits_and_runs_ten_seconds() {
        let s = parse_segments(JSON);
        let mut n = NextEpisode::new(&s, 2_900_000, true);
        assert_eq!(n.at(2_699_000), NextUp::Idle);
        assert_eq!(n.at(2_700_000), NextUp::Counting { secs_left: 10 });
        assert_eq!(n.at(2_706_500), NextUp::Counting { secs_left: 4 });
        assert_eq!(n.at(2_710_000), NextUp::Go);
    }

    #[test]
    fn without_a_credits_segment_it_uses_the_last_thirty_seconds() {
        let mut n = NextEpisode::new(&[], 1_000_000, true);
        assert_eq!(n.at(969_000), NextUp::Idle);
        assert_eq!(n.at(970_000), NextUp::Counting { secs_left: 10 });
    }

    #[test]
    fn it_never_starts_without_a_next_episode_and_cancel_sticks_until_the_viewer_seeks_back() {
        let mut none = NextEpisode::new(&[], 1_000_000, false);
        assert_eq!(none.at(990_000), NextUp::Idle, "nothing to play next");
        let mut n = NextEpisode::new(&[], 1_000_000, true);
        assert!(matches!(n.at(975_000), NextUp::Counting { .. }));
        n.cancel();
        assert_eq!(n.at(985_000), NextUp::Idle);
        assert_eq!(n.at(500_000), NextUp::Idle, "seeking back re-arms it");
        assert!(matches!(n.at(975_000), NextUp::Counting { .. }));
    }
}
