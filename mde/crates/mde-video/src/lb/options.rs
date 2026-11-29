//! W866: the playback options panel. Every colour-key action also lives here (R2), and changes
//! apply live (Left/Right cycles a value and the host applies it at once = live preview, Q29).

use super::playback::Context;
use leanback::screen::{Effect, Legend, Route, Screen};
use leanback::Action;

#[derive(Debug, Clone, PartialEq)]
pub struct OptRow {
    /// Stable key sent to the host: `opt:<id>:<index>` for choices, `opt:<id>` for actions.
    pub id: &'static str,
    pub label: String,
    /// Empty for plain actions (Bookmark, Download, Record, Guide).
    pub choices: Vec<String>,
    pub selected: usize,
}

impl OptRow {
    fn choice(id: &'static str, label: &str, choices: Vec<String>, selected: usize) -> Self {
        Self { id, label: label.into(), selected: selected.min(choices.len().saturating_sub(1)), choices }
    }

    fn action(id: &'static str, label: &str) -> Self {
        Self { id, label: label.into(), choices: vec![], selected: 0 }
    }

    pub fn value(&self) -> Option<&str> {
        self.choices.get(self.selected).map(String::as_str)
    }
}

/// What the current media offers, filled in by the host from the playback plan.
#[derive(Debug, Clone, Default)]
pub struct OptionsCaps {
    pub audio: Vec<String>,
    pub audio_selected: usize,
    /// First entry is "Off".
    pub subtitles: Vec<String>,
    pub subtitle_selected: usize,
    pub subtitle_size: usize,
    pub quality: Vec<String>,
    pub quality_selected: usize,
    pub bookmarked: bool,
    pub can_download: bool,
    pub can_record: bool,
}

pub const SPEEDS: [&str; 5] = ["0.75x", "1x", "1.25x", "1.5x", "2x"];
pub const SUB_SIZES: [&str; 4] = ["Small", "Medium", "Large", "Extra large"];
pub const SUB_DELAYS: [&str; 7] = ["-1.0 s", "-0.5 s", "-0.1 s", "0", "+0.1 s", "+0.5 s", "+1.0 s"];

pub struct OptionsScreen {
    rows: Vec<OptRow>,
    focus: usize,
}

impl OptionsScreen {
    pub fn new(ctx: Context, caps: &OptionsCaps) -> Self {
        let mut rows = vec![];
        if caps.audio.len() > 1 {
            rows.push(OptRow::choice("audio", "Audio", caps.audio.clone(), caps.audio_selected));
        }
        if !caps.subtitles.is_empty() {
            rows.push(OptRow::choice("subtitles", "Subtitles", caps.subtitles.clone(), caps.subtitle_selected));
            rows.push(OptRow::choice("sub_size", "Subtitle size", SUB_SIZES.iter().map(|s| s.to_string()).collect(), caps.subtitle_size));
            rows.push(OptRow::choice("sub_delay", "Subtitle delay", SUB_DELAYS.iter().map(|s| s.to_string()).collect(), 3));
        }
        if !ctx.is_live() {
            rows.push(OptRow::choice("speed", "Speed", SPEEDS.iter().map(|s| s.to_string()).collect(), 1));
        }
        if !caps.quality.is_empty() {
            rows.push(OptRow::choice("quality", "Quality", caps.quality.clone(), caps.quality_selected));
        }
        if ctx.can_bookmark() {
            rows.push(OptRow::action("bookmark", if caps.bookmarked { "Remove bookmark" } else { "Bookmark" }));
        }
        if caps.can_download {
            rows.push(OptRow::action("download", "Download"));
        }
        if ctx.is_live() {
            rows.push(OptRow::action("guide", "Guide"));
            if caps.can_record {
                rows.push(OptRow::action("record", "Record"));
            }
        }
        Self { rows, focus: 0 }
    }

    pub fn rows(&self) -> &[OptRow] {
        &self.rows
    }

    /// Ids of the actions the four colour keys perform in `ctx`, so a test can assert R2.
    pub fn colour_actions(ctx: Context, can_record: bool) -> Vec<&'static str> {
        let mut v = vec![];
        if ctx.is_live() {
            v.push("guide");
            if can_record {
                v.push("record");
            }
        }
        if ctx.can_bookmark() {
            v.push("bookmark");
        }
        v
    }

    fn cycle(&mut self, delta: i32) -> Vec<Effect> {
        let Some(r) = self.rows.get_mut(self.focus) else { return vec![] };
        if r.choices.is_empty() {
            return vec![];
        }
        let n = r.choices.len() as i32;
        r.selected = (r.selected as i32 + delta).rem_euclid(n) as usize;
        vec![Effect::Custom(format!("opt:{}:{}", r.id, r.selected))]
    }
}

impl Screen for OptionsScreen {
    fn route(&self) -> Route {
        Route::Options
    }

    fn handle(&mut self, action: Action, _now: u64) -> Vec<Effect> {
        let n = self.rows.len();
        if n == 0 {
            return vec![];
        }
        match action {
            Action::Up => {
                self.focus = (self.focus + n - 1) % n;
                vec![]
            }
            Action::Down => {
                self.focus = (self.focus + 1) % n;
                vec![]
            }
            Action::Left => self.cycle(-1),
            Action::Right => self.cycle(1),
            Action::Ok => {
                let r = &self.rows[self.focus];
                if r.choices.is_empty() {
                    // Actions close the panel after running.
                    vec![Effect::Custom(format!("opt:{}", r.id)), Effect::Pop]
                } else {
                    self.cycle(1)
                }
            }
            Action::Menu | Action::OkLong | Action::Info => vec![Effect::Pop],
            Action::Digit(d) => {
                // Item-N jump (Q6).
                let i = if d == 0 { 9 } else { d as usize - 1 };
                if i < n {
                    self.focus = i;
                }
                vec![]
            }
            _ => vec![],
        }
    }

    fn legend(&self) -> Legend {
        Legend::default()
    }

    fn focused(&self) -> Option<u32> {
        (!self.rows.is_empty()).then_some(self.focus as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leanback::testkit::Harness;

    fn caps() -> OptionsCaps {
        OptionsCaps {
            audio: vec!["English".into(), "German".into()],
            subtitles: vec!["Off".into(), "English".into()],
            quality: vec!["Auto".into(), "720p".into()],
            can_download: true,
            can_record: true,
            ..Default::default()
        }
    }

    #[test]
    fn rows_follow_the_media_and_left_right_apply_live_and_wrap() {
        // Merged from `rows_follow_the_media` and `left_right_apply_live_and_wrap`; each runs in its own closure.
        (|| {
        let s = OptionsScreen::new(Context::Film, &OptionsCaps::default());
        let ids: Vec<_> = s.rows().iter().map(|r| r.id).collect();
        assert_eq!(ids, vec!["speed"], "nothing to choose: only speed");
        let s = OptionsScreen::new(Context::Live, &caps());
        let ids: Vec<_> = s.rows().iter().map(|r| r.id).collect();
        assert!(ids.contains(&"guide") && ids.contains(&"record") && !ids.contains(&"speed"));
    })();
        (|| {
        let mut h = Harness::new(Box::new(OptionsScreen::new(Context::Episode, &caps())));
        h.run("Right");
        assert!(h.took(&Effect::Custom("opt:audio:1".into())));
        h.run("Right");
        assert!(h.took(&Effect::Custom("opt:audio:0".into())), "wraps");
        h.run("Left");
        assert!(h.took(&Effect::Custom("opt:audio:1".into())));
    })();
    }

    #[test]
    fn actions_run_and_close_the_panel_and_r2_every_colour_key_action_is_also_a_row() {
        // Merged from `actions_run_and_close_the_panel` and `r2_every_colour_key_action_is_also_a_row`; each runs in its own closure.
        (|| {
        // Walk to the bookmark row.
        let mut s = OptionsScreen::new(Context::Feed, &caps());
        let i = s.rows().iter().position(|r| r.id == "bookmark").unwrap();
        for _ in 0..i {
            s.handle(Action::Down, 0);
        }
        assert_eq!(s.handle(Action::Ok, 0), vec![Effect::Custom("opt:bookmark".into()), Effect::Pop]);
    })();
        (|| {
        for ctx in [Context::Live, Context::Episode, Context::Bookmark, Context::Feed, Context::Film] {
            let s = OptionsScreen::new(ctx, &caps());
            for a in OptionsScreen::colour_actions(ctx, true) {
                assert!(s.rows().iter().any(|r| r.id == a), "{ctx:?}: {a} missing from the options panel");
            }
        }
    })();
    }

    #[test]
    fn the_bookmark_row_reflects_the_state_and_menu_closes_and_digits_jump() {
        // Merged from `the_bookmark_row_reflects_the_state` and `menu_closes_and_digits_jump`; each runs in its own closure.
        (|| {
        let s = OptionsScreen::new(Context::Bookmark, &OptionsCaps { bookmarked: true, ..Default::default() });
        assert!(s.rows().iter().any(|r| r.label == "Remove bookmark"));
    })();
        (|| {
        let mut s = OptionsScreen::new(Context::Episode, &caps());
        s.handle(Action::Digit(3), 0);
        assert_eq!(s.focused(), Some(2));
        assert_eq!(s.handle(Action::Menu, 0), vec![Effect::Pop]);
    })();
    }
}
