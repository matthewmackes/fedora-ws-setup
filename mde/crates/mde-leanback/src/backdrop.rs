//! The shared backdrop (W1137): the focused item's fan art behind a screen, crossfading when focus moves. One opacity and
//! one fade time for Video and Music (they had 0.55 and 0.45 and no fade). Pure: the view asks what to draw at a time.
//!
//! The picture is drawn at [`OPACITY`] over the dark base, with a scrim ([`SCRIM_CSS`]) so text stays readable. When
//! reduced motion is on (`Motion::REDUCED`, fade 0 ms) a change is an instant swap.

use crate::motion::Motion;

/// How strong the fan art is: half, so the base colour and the scrim still carry the screen.
pub const OPACITY: f32 = 0.5;

/// A darkening gradient laid over the picture, strongest at the bottom where the legend and text sit.
pub const SCRIM_CSS: &str = ".lb-backdrop-scrim { background-image: linear-gradient(to bottom, rgba(11,13,16,0.35), rgba(11,13,16,0.85)); }";

/// What to draw: up to two pictures with their alpha (already multiplied by [`OPACITY`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The picture fading out, if a crossfade is running.
    pub outgoing: Option<(String, f32)>,
    /// The picture fading in (or fully shown).
    pub incoming: Option<(String, f32)>,
}

#[derive(Debug, Default)]
pub struct Backdrop {
    from: Option<String>,
    to: Option<String>,
    changed_ms: u64,
}

impl Backdrop {
    /// Focus moved to an item whose art is `url` (None = no art). Setting the same picture again changes nothing, so a
    /// refresh does not restart the fade.
    pub fn set(&mut self, url: Option<&str>, now_ms: u64, fade_ms: u64) {
        if self.to.as_deref() == url {
            return;
        }
        // If a fade is still running, the picture that is mostly visible becomes the one to fade from.
        let mid_fade = fade_ms > 0 && now_ms.saturating_sub(self.changed_ms) < fade_ms;
        self.from = if mid_fade && now_ms.saturating_sub(self.changed_ms) * 2 < fade_ms { self.from.take() } else { self.to.take() };
        self.to = url.map(String::from);
        self.changed_ms = now_ms;
    }

    /// The pictures and alphas at `now_ms`, for a fade of `motion.backdrop_ms`.
    pub fn frame(&self, now_ms: u64, motion: &Motion) -> Frame {
        let fade = motion.backdrop_ms as u64;
        let t = if fade == 0 { 1.0 } else { (now_ms.saturating_sub(self.changed_ms) as f32 / fade as f32).clamp(0.0, 1.0) };
        let incoming = self.to.clone().map(|u| (u, t * OPACITY));
        let outgoing = if t < 1.0 { self.from.clone().map(|u| (u, (1.0 - t) * OPACITY)) } else { None };
        Frame { outgoing, incoming }
    }

    /// True while a crossfade is running (the view keeps redrawing until it is not).
    pub fn animating(&self, now_ms: u64, motion: &Motion) -> bool {
        (motion.backdrop_ms as u64) > 0 && now_ms.saturating_sub(self.changed_ms) < motion.backdrop_ms as u64 && (self.from.is_some() || self.to.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> Option<&str> {
        Some(x)
    }

    #[test]
    fn a_new_picture_fades_in_while_the_old_fades_out_at_half_strength_overall() {
        let m = Motion::STANDARD; // 250 ms
        let mut b = Backdrop::default();
        b.set(s("a.jpg"), 0, 250);
        assert_eq!(b.frame(250, &m).incoming, Some(("a.jpg".into(), OPACITY)));
        b.set(s("b.jpg"), 1_000, 250);
        let mid = b.frame(1_125, &m);
        assert_eq!(mid.outgoing.as_ref().map(|o| o.0.as_str()), Some("a.jpg"));
        let (_, out_a) = mid.outgoing.unwrap();
        let (_, in_a) = mid.incoming.unwrap();
        assert!((out_a - 0.25).abs() < 0.001 && (in_a - 0.25).abs() < 0.001, "halfway: {out_a} {in_a}");
        let done = b.frame(1_250, &m);
        assert_eq!((done.outgoing, done.incoming), (None, Some(("b.jpg".into(), OPACITY))));
        assert!(!b.animating(1_250, &m) && b.animating(1_100, &m));
    }

    #[test]
    fn reduced_motion_swaps_instantly_and_the_same_picture_does_not_restart_the_fade() {
        let mut b = Backdrop::default();
        b.set(s("a.jpg"), 0, 0);
        b.set(s("b.jpg"), 500, 0);
        let f = b.frame(500, &Motion::REDUCED);
        assert_eq!((f.outgoing, f.incoming), (None, Some(("b.jpg".into(), OPACITY))));
        assert!(!b.animating(500, &Motion::REDUCED));
        let mut c = Backdrop::default();
        c.set(s("a.jpg"), 0, 250);
        c.set(s("a.jpg"), 200, 250);
        assert_eq!(c.frame(250, &Motion::STANDARD).incoming.map(|i| i.1), Some(OPACITY), "the refresh did not restart the fade");
    }

    #[test]
    fn no_art_fades_the_old_picture_out_and_leaves_nothing_in() {
        let m = Motion::STANDARD;
        let mut b = Backdrop::default();
        b.set(s("a.jpg"), 0, 250);
        b.set(None, 1_000, 250);
        let mid = b.frame(1_125, &m);
        assert_eq!(mid.incoming, None);
        assert!(mid.outgoing.is_some());
        assert_eq!(b.frame(1_300, &m), Frame { outgoing: None, incoming: None });
    }

    #[test]
    fn changing_again_mid_fade_fades_from_the_picture_that_is_mostly_visible() {
        let m = Motion::STANDARD;
        let mut b = Backdrop::default();
        b.set(s("a.jpg"), 0, 250);
        b.set(s("b.jpg"), 1_000, 250);
        b.set(s("c.jpg"), 1_060, 250); // b is only 24% in: a is still the bigger picture
        assert_eq!(b.frame(1_060, &m).outgoing.map(|o| o.0), Some("a.jpg".into()));
        let mut d = Backdrop::default();
        d.set(s("a.jpg"), 0, 250);
        d.set(s("b.jpg"), 1_000, 250);
        d.set(s("c.jpg"), 1_200, 250); // b is 80% in
        assert_eq!(d.frame(1_200, &m).outgoing.map(|o| o.0), Some("b.jpg".into()));
        assert!(SCRIM_CSS.contains("lb-backdrop-scrim"));
    }
}
