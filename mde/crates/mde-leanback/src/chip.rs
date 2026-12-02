//! The Now Playing chip (W1143): a small "what is playing" pill in the status strip on Home, so music keeps its
//! presence while the viewer browses video or Settings. OK opens the player screen of the app that owns it; a
//! long press opens the queue options. Pure view model: text, icon name and key handling.

use crate::action::Action;
use crate::app::{AppId, NowPlaying};
use crate::screen::{Effect, Route};

/// `Effect::Custom` for a long press on the chip.
pub const QUEUE_OPTIONS: &str = "chip:queue-options";
/// The longest the chip text gets before it is cut with an ellipsis, so it never pushes the clock off the strip.
pub const MAX_CHARS: usize = 48;

#[derive(Debug, Clone, PartialEq)]
pub struct Chip {
    pub app: AppId,
    pub text: String,
    /// Icon name for the Material set: `play` while playing, `pause` when paused.
    pub icon: &'static str,
    pub art: Option<String>,
}

impl Chip {
    pub fn new(app: AppId, np: &NowPlaying) -> Self {
        let full = match (np.title.trim(), np.subtitle.trim()) {
            (t, "") => t.to_string(),
            ("", s) => s.to_string(),
            (t, s) => format!("{t} \u{2014} {s}"),
        };
        Self { app, text: ellipsize(&full, MAX_CHARS), icon: if np.playing { "pause" } else { "play" }, art: np.art.clone() }
    }

    /// The route the chip opens: music's Now Playing, or the player of the app that owns it.
    pub fn route(&self) -> Route {
        match self.app {
            AppId::Music => Route::NowPlaying,
            _ => Route::Playback,
        }
    }

    pub fn handle(&self, action: Action) -> Vec<Effect> {
        match action {
            Action::Ok => vec![Effect::Open(self.app, self.route())],
            Action::OkLong | Action::Menu => vec![Effect::Custom(QUEUE_OPTIONS.into())],
            _ => Vec::new(),
        }
    }
}

fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn np(title: &str, sub: &str, playing: bool) -> NowPlaying {
        NowPlaying { title: title.into(), subtitle: sub.into(), playing, art: Some("cover".into()) }
    }

    #[test]
    fn the_text_joins_title_and_subtitle_and_copes_with_either_missing() {
        assert_eq!(Chip::new(AppId::Music, &np("So What", "Miles Davis", true)).text, "So What \u{2014} Miles Davis");
        assert_eq!(Chip::new(AppId::Music, &np("So What", "", true)).text, "So What");
        assert_eq!(Chip::new(AppId::Music, &np("", "Miles Davis", true)).text, "Miles Davis");
        assert_eq!(Chip::new(AppId::Music, &np("  ", "  ", true)).text, "");
    }

    #[test]
    fn the_icon_shows_the_action_you_would_get_and_long_text_is_cut() {
        assert_eq!(Chip::new(AppId::Music, &np("a", "b", true)).icon, "pause");
        assert_eq!(Chip::new(AppId::Music, &np("a", "b", false)).icon, "play");
        let long = Chip::new(AppId::Music, &np(&"x".repeat(100), "", true));
        assert_eq!(long.text.chars().count(), MAX_CHARS);
        assert!(long.text.ends_with('\u{2026}'));
        assert_eq!(long.art.as_deref(), Some("cover"));
    }

    #[test]
    fn ok_opens_the_owners_player_and_a_long_press_opens_queue_options() {
        let m = Chip::new(AppId::Music, &np("a", "b", true));
        assert_eq!(m.handle(Action::Ok), [Effect::Open(AppId::Music, Route::NowPlaying)]);
        assert_eq!(m.handle(Action::OkLong), [Effect::Custom(QUEUE_OPTIONS.into())]);
        assert_eq!(m.handle(Action::Menu), [Effect::Custom(QUEUE_OPTIONS.into())]);
        assert!(m.handle(Action::Up).is_empty());
        let v = Chip::new(AppId::Video, &np("a", "b", true));
        assert_eq!(v.handle(Action::Ok), [Effect::Open(AppId::Video, Route::Playback)]);
    }
}
