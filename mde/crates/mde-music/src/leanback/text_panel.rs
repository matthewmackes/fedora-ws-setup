//! A reading card (W1062): a title, a line saying where it is from, and a body that scrolls a paragraph at a time. Used for a
//! headline and its summary on Happening Now, and for an artist's bio and credits. Back leaves it; the volume keys still work.

use ::leanback::screen::{Legend, Route, Screen};
use ::leanback::{Action, Effect};

pub struct TextPanel {
    title: String,
    byline: String,
    paragraphs: Vec<String>,
    /// The first paragraph shown.
    top: usize,
}

impl TextPanel {
    pub fn new(title: &str, byline: &str, body: &str) -> Self {
        let paragraphs: Vec<String> = body.split("\n\n").map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|p| !p.is_empty()).collect();
        Self { title: title.to_string(), byline: byline.to_string(), paragraphs, top: 0 }
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn byline(&self) -> &str {
        &self.byline
    }

    /// The paragraphs from the scroll position on.
    pub fn visible(&self) -> &[String] {
        &self.paragraphs[self.top.min(self.paragraphs.len())..]
    }

    pub fn can_scroll_down(&self) -> bool {
        self.top + 1 < self.paragraphs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paragraphs.is_empty()
    }
}

impl Screen for TextPanel {
    fn route(&self) -> Route {
        Route::Other("text".into())
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        match action {
            Action::Down | Action::PageDown if self.can_scroll_down() => {
                self.top += 1;
                vec![]
            }
            Action::Up | Action::PageUp => {
                self.top = self.top.saturating_sub(1);
                vec![]
            }
            a => super::keys::global(a).filter(|e| matches!(e, Effect::VolumeStep(_) | Effect::VolumeMute)).into_iter().collect(),
        }
    }

    fn legend(&self) -> Legend {
        Legend::default()
    }

    fn focused(&self) -> Option<u32> {
        Some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::leanback::testkit::Harness;

    #[test]
    fn the_body_is_split_into_clean_paragraphs_and_empty_text_is_empty() {
        let p = TextPanel::new("T", "Source \u{b7} 5m", "First   paragraph\nwraps.\n\n\n\nSecond paragraph.");
        assert_eq!((p.title(), p.byline()), ("T", "Source \u{b7} 5m"));
        assert_eq!(p.visible(), ["First paragraph wraps.", "Second paragraph."]);
        assert!(TextPanel::new("T", "", "  \n\n ").is_empty());
    }

    #[test]
    fn down_and_up_scroll_a_paragraph_at_a_time_within_the_text_and_back_is_left_to_the_navigator() {
        let mut h = Harness::new(Box::new(TextPanel::new("T", "", "a\n\nb\n\nc")));
        h.run("Down Down Down Down");
        let mut p = TextPanel::new("T", "", "a\n\nb\n\nc");
        assert!(p.can_scroll_down());
        p.handle(Action::Down, 0);
        p.handle(Action::Down, 0);
        assert_eq!(p.visible(), ["c"]);
        assert!(!p.can_scroll_down(), "stops at the last paragraph");
        p.handle(Action::Down, 0);
        assert_eq!(p.visible(), ["c"], "no further");
        p.handle(Action::Up, 0);
        assert_eq!(p.visible(), ["b", "c"]);
        for _ in 0..5 {
            p.handle(Action::Up, 0);
        }
        assert_eq!(p.visible().len(), 3, "back at the top");
        assert_eq!(p.handle(Action::VolumeUp, 0), vec![Effect::VolumeStep(1)]);
    }
}
