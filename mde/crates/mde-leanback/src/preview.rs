//! Guide live preview control (W853): the focused channel plays muted in a corner, but only after
//! focus has been still for a moment, and never more than one preview pipeline at a time.

/// Focus must rest this long before a preview starts (fast scrolling starts nothing).
pub const SETTLE_MS: u64 = 800;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewCommand {
    /// Start previewing this channel (stops any earlier preview first, in the same step).
    Start(String),
    /// Tear the preview down.
    Stop,
}

#[derive(Debug, Default)]
pub struct PreviewController {
    enabled: bool,
    /// What is focused now and since when.
    focus: Option<(String, u64)>,
    /// What is actually previewing.
    playing: Option<String>,
    /// Hardware decode is busy (the main stream holds it): show a still instead.
    decoder_busy: bool,
}

impl PreviewController {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, ..Default::default() }
    }

    pub fn set_enabled(&mut self, on: bool) -> Option<PreviewCommand> {
        self.enabled = on;
        if !on {
            return self.stop();
        }
        None
    }

    pub fn set_decoder_busy(&mut self, busy: bool) -> Option<PreviewCommand> {
        self.decoder_busy = busy;
        if busy {
            return self.stop();
        }
        None
    }

    fn stop(&mut self) -> Option<PreviewCommand> {
        self.playing.take().map(|_| PreviewCommand::Stop)
    }

    /// Focus moved to `channel` (or to nothing). Any running preview stops at once.
    pub fn focus(&mut self, channel: Option<&str>, now_ms: u64) -> Option<PreviewCommand> {
        let same = matches!((&self.focus, channel), (Some((c, _)), Some(n)) if c == n);
        if same {
            return None;
        }
        self.focus = channel.map(|c| (c.to_string(), now_ms));
        self.stop()
    }

    /// Call on a timer. Starts the preview once focus has settled.
    pub fn tick(&mut self, now_ms: u64) -> Option<PreviewCommand> {
        if !self.enabled || self.decoder_busy || self.playing.is_some() {
            return None;
        }
        match &self.focus {
            Some((c, since)) if now_ms.saturating_sub(*since) >= SETTLE_MS => {
                let c = c.clone();
                self.playing = Some(c.clone());
                Some(PreviewCommand::Start(c))
            }
            _ => None,
        }
    }

    pub fn playing(&self) -> Option<&str> {
        self.playing.as_deref()
    }

    /// The guide closed or the user tuned: stop everything.
    pub fn close(&mut self) -> Option<PreviewCommand> {
        self.focus = None;
        self.stop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_starts_only_after_focus_settles_and_fast_and_moving_focus_stops_the_running_preview_and_there_i() {
        // Merged from `a_preview_starts_only_after_focus_settles_and_fast_scrolling_starts_no_streams` and `moving_focus_stops_the_running_preview_and_there_i_and_refocusing_the_same_channel_changes_nothing`; each runs in its own closure.
        (|| {
        // Merged from `a_preview_starts_only_after_focus_settles` and `fast_scrolling_starts_no_streams`; each runs in its own closure.
        (|| {
        let mut p = PreviewController::new(true);
        p.focus(Some("a"), 0);
        assert_eq!(p.tick(SETTLE_MS - 1), None);
        assert_eq!(p.tick(SETTLE_MS), Some(PreviewCommand::Start("a".into())));
        assert_eq!(p.playing(), Some("a"));
    })();
        (|| {
        let mut p = PreviewController::new(true);
        let mut started = 0;
        for (i, ch) in ["a", "b", "c", "d", "e", "f"].iter().enumerate() {
            p.focus(Some(ch), i as u64 * 200);
            if let Some(PreviewCommand::Start(_)) = p.tick(i as u64 * 200 + 100) {
                started += 1;
            }
        }
        assert_eq!(started, 0, "focus moved every 200 ms");
    })();
    })();
        (|| {
        // Merged from `moving_focus_stops_the_running_preview_and_there_is_at_most_one` and `refocusing_the_same_channel_changes_nothing`; each runs in its own closure.
        (|| {
        let mut p = PreviewController::new(true);
        p.focus(Some("a"), 0);
        p.tick(1000);
        assert_eq!(p.focus(Some("b"), 1100), Some(PreviewCommand::Stop));
        assert_eq!(p.playing(), None, "nothing plays while the new focus settles");
        assert_eq!(p.tick(1100 + SETTLE_MS), Some(PreviewCommand::Start("b".into())));
        assert_eq!(p.playing(), Some("b"));
    })();
        (|| {
        let mut p = PreviewController::new(true);
        p.focus(Some("a"), 0);
        p.tick(1000);
        assert_eq!(p.focus(Some("a"), 1500), None);
        assert_eq!(p.playing(), Some("a"));
    })();
    })();
    }

    #[test]
    fn disabled_or_busy_decoder_means_no_preview_and_turning_it_off_or_closing_stops_a_running_preview() {
        // Merged from `disabled_or_busy_decoder_means_no_preview` and `turning_it_off_or_closing_stops_a_running_preview`; each runs in its own closure.
        (|| {
        let mut p = PreviewController::new(false);
        p.focus(Some("a"), 0);
        assert_eq!(p.tick(5000), None);
        let mut p = PreviewController::new(true);
        p.set_decoder_busy(true);
        p.focus(Some("a"), 0);
        assert_eq!(p.tick(5000), None, "decoder busy: show a still instead");
        p.set_decoder_busy(false);
        assert_eq!(p.tick(5000), Some(PreviewCommand::Start("a".into())));
    })();
        (|| {
        let mut p = PreviewController::new(true);
        p.focus(Some("a"), 0);
        p.tick(1000);
        assert_eq!(p.set_enabled(false), Some(PreviewCommand::Stop));
        let mut p = PreviewController::new(true);
        p.focus(Some("a"), 0);
        p.tick(1000);
        assert_eq!(p.close(), Some(PreviewCommand::Stop));
        assert_eq!(p.tick(9999), None);
    })();
    }
}
