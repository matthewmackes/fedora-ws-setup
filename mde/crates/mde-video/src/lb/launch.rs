//! W880 (Video side): the Music tile on the shared Home starts Neighbourhood Music in Lean Back. The code is the
//! toolkit's (`leanback::launch`); Video only refuses to launch itself.

use leanback::launch::{launch as start, App};

/// `Effect::Custom` key -> start that app. The error is a sentence for a toast.
pub fn launch(effect: &str) -> Result<(), String> {
    match App::from_effect_key(effect) {
        Some(App::Video) => Err("Neighbourhood Video is already open".into()),
        Some(app) => start(app),
        None => Err("Unknown app".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_does_not_launch_itself_and_unknown_keys_are_errors() {
        assert!(launch("launch:video").unwrap_err().contains("already open"));
        assert!(launch("launch:zzz").is_err());
        assert!(launch("").is_err());
        assert!(launch("tune:1").is_err());
    }
}
