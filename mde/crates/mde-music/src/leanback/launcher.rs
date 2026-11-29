//! Lean Back launcher (W880). The contract and the code are shared with Video in `leanback::launch`; this file only
//! keeps the names Music already used.

pub use leanback::launch::{launch, App as Target};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_is_started_with_the_leanback_flag_and_effect_key_round_trips() {
        // Merged from `video_is_started_with_the_leanback_flag` and `effect_key_round_trips`; each runs in its own closure.
        (|| {
        assert_eq!(Target::Video.command(), ("neighbourhood-video", ["--leanback"]));
    })();
        (|| {
        let t = Target::Video;
        assert_eq!(Target::from_effect_key(t.effect_key()), Some(t));
        assert_eq!(Target::from_effect_key("launch:other"), None);
    })();
    }
}
