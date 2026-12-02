//! Which screensaver scene to show (W1196): the box has one screensaver that follows what it was last doing.
//! Music playing gets the Visual Stage (`mde-stage`), a video session gets fanart from what was last watched,
//! anything else gets the ambient clock and weather scene Music already has. A "Powered by MDE TV" credit is a
//! toggle. The "Still watching?" guard is the shared one in `idle.rs`. Pure.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Last {
    Nothing,
    Video,
    Music,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    /// The Visual Stage, coloured by the music.
    Stage,
    /// Slow fanart from the last video.
    Fanart,
    /// Clock and weather on a calm background.
    Ambient,
}

pub fn pick(last: Last, music_playing: bool, have_fanart: bool, reduced_motion: bool) -> Scene {
    if music_playing && !reduced_motion {
        return Scene::Stage;
    }
    match last {
        Last::Video if have_fanart => Scene::Fanart,
        _ => Scene::Ambient,
    }
}

/// Fanart changes every this many seconds; with reduced motion it never changes (one still picture).
pub fn fanart_interval_secs(reduced_motion: bool) -> Option<u64> {
    if reduced_motion {
        None
    } else {
        Some(45)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_playing_gets_the_stage() {
        assert_eq!(pick(Last::Music, true, false, false), Scene::Stage);
        assert_eq!(pick(Last::Video, true, true, false), Scene::Stage, "music beats the last video");
    }

    #[test]
    fn a_video_session_gets_fanart_when_there_is_some() {
        assert_eq!(pick(Last::Video, false, true, false), Scene::Fanart);
        assert_eq!(pick(Last::Video, false, false, false), Scene::Ambient, "no fanart to show");
    }

    #[test]
    fn everything_else_is_ambient_and_reduced_motion_never_picks_the_busy_stage() {
        assert_eq!(pick(Last::Nothing, false, false, false), Scene::Ambient);
        assert_eq!(pick(Last::Music, false, false, false), Scene::Ambient, "music paused");
        assert_eq!(pick(Last::Music, true, false, true), Scene::Ambient, "the stage moves; reduced motion asks for calm");
        assert_eq!(fanart_interval_secs(false), Some(45));
        assert_eq!(fanart_interval_secs(true), None);
    }
}
