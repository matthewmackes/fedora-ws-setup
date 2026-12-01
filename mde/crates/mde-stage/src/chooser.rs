//! Choosing a scene: the mood and tempo of the music pick from a small set, the weather adds its own scene when it is
//! precipitating, and a per-track seed varies the choice between tracks while keeping one track's scene steady.

use crate::mood::{Mood, Tempo};
use crate::scene::SceneId;
use crate::weather::Sky;

/// The scenes that suit this music and sky, best first.
pub fn candidates(mood: Mood, tempo: Tempo, sky: Sky) -> Vec<SceneId> {
    let mut v = match (mood, tempo) {
        (Mood::Calm, Tempo::Slow) => vec![SceneId::Wash, SceneId::Art, SceneId::Aircraft, SceneId::Aurora, SceneId::Tree, SceneId::Rings],
        (Mood::Calm, _) => vec![SceneId::Rings, SceneId::Waves, SceneId::Spiral, SceneId::Wash],
        (Mood::Warm, Tempo::Fast) => vec![SceneId::Mirror, SceneId::Radial, SceneId::Spectrogram, SceneId::Lissajous, SceneId::Bars],
        (Mood::Warm, _) => vec![SceneId::Mirror, SceneId::Art, SceneId::Vu, SceneId::LedMeter, SceneId::Scope, SceneId::Rings],
        (Mood::Upbeat, Tempo::Fast) => vec![SceneId::Bars, SceneId::Tunnel, SceneId::Dots, SceneId::Starfield, SceneId::Radial],
        (Mood::Upbeat, _) => vec![SceneId::Bars, SceneId::Mirror, SceneId::Starfield],
    };
    // Weather that moves (rain, snow, a storm) gets its own scene among the choices.
    if matches!(sky, Sky::Rain | Sky::Snow | Sky::Storm) {
        if !v.contains(&SceneId::Particles) {
            v.push(SceneId::Particles);
        }
        // ...and the radar, so you can see where it is coming from (the scene draws nothing until the picture has arrived).
        v.push(SceneId::Radar);
    }
    v
}

/// The scene for a track: one of the candidates, chosen by `seed` (use a hash of the track id) so a track always gets the
/// same scene but different tracks vary.
pub fn pick(mood: Mood, tempo: Tempo, sky: Sky, seed: u64) -> SceneId {
    let c = candidates(mood, tempo, sky);
    c[(seed % c.len() as u64) as usize]
}

/// A stable seed from a track id (FNV-1a), so the choice does not change between runs.
pub fn seed_of(id: &str) -> u64 {
    id.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calm_slow_music_gets_a_gentle_scene_and_loud_fast_music_a_lively_one() {
        assert_eq!(candidates(Mood::Calm, Tempo::Slow, Sky::Clear)[0], SceneId::Wash);
        assert_eq!(candidates(Mood::Upbeat, Tempo::Fast, Sky::Clear)[0], SceneId::Bars);
        assert_eq!(candidates(Mood::Warm, Tempo::Medium, Sky::Clear)[0], SceneId::Mirror);
    }

    #[test]
    fn precipitation_adds_the_particle_scene_once_and_clear_weather_does_not() {
        for sky in [Sky::Rain, Sky::Snow, Sky::Storm] {
            let c = candidates(Mood::Calm, Tempo::Slow, sky);
            assert_eq!(c.iter().filter(|s| **s == SceneId::Particles).count(), 1, "{sky:?}");
        }
        assert!(!candidates(Mood::Calm, Tempo::Slow, Sky::Clear).contains(&SceneId::Particles));
        assert_eq!(candidates(Mood::Upbeat, Tempo::Fast, Sky::Rain).iter().filter(|s| **s == SceneId::Particles).count(), 1, "not added twice");
    }

    #[test]
    fn a_track_keeps_its_scene_different_tracks_vary_and_every_scene_is_reachable() {
        let a = seed_of("track-1");
        assert_eq!(pick(Mood::Warm, Tempo::Medium, Sky::Clear, a), pick(Mood::Warm, Tempo::Medium, Sky::Clear, a));
        let mut seen = std::collections::HashSet::new();
        for mood in [Mood::Calm, Mood::Upbeat, Mood::Warm] {
            for tempo in [Tempo::Slow, Tempo::Medium, Tempo::Fast] {
                for sky in [Sky::Clear, Sky::Rain] {
                    for s in 0..12u64 {
                        seen.insert(pick(mood, tempo, sky, s));
                    }
                }
            }
        }
        assert_eq!(seen.len(), SceneId::ALL.len(), "{seen:?}");
        assert_ne!(seed_of("a"), seed_of("b"));
    }
}
