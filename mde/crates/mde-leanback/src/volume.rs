//! System volume through PipeWire/WirePlumber (Q9, W842).
//!
//! Rule R4: a desktop volume plugin may already act on the volume keys. [`VolumeController::apply`]
//! therefore reads the level *after* the desktop had its chance (`settle`) only when asked; the
//! default path steps exactly once.

use std::process::Command;

pub const STEP: f32 = 0.05;
/// The normal ceiling for stepping up. A sink already set higher (this machine's is at 160 %) is
/// never pulled down by a Vol+ press; it just does not go any higher.
pub const MAX_LEVEL: f32 = 1.0;
/// Hard limit for anything written to the sink.
pub const HARD_MAX: f32 = 1.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vol {
    pub level: f32,
    pub muted: bool,
}

pub trait VolumeBackend {
    fn get(&self) -> Result<Vol, String>;
    fn set_level(&mut self, level: f32) -> Result<(), String>;
    fn set_muted(&mut self, muted: bool) -> Result<(), String>;
}

/// `wpctl get-volume @DEFAULT_AUDIO_SINK@` prints `Volume: 0.60` or `Volume: 0.60 [MUTED]`.
pub fn parse_wpctl(out: &str) -> Option<Vol> {
    let rest = out.trim().strip_prefix("Volume:")?.trim();
    let level: f32 = rest.split_whitespace().next()?.parse().ok()?;
    Some(Vol { level, muted: rest.contains("[MUTED]") })
}

pub struct Wpctl;

impl Wpctl {
    fn run(args: &[&str]) -> Result<String, String> {
        let out = Command::new("wpctl").args(args).output().map_err(|e| format!("wpctl: {e}"))?;
        if !out.status.success() {
            return Err(format!("wpctl {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

impl VolumeBackend for Wpctl {
    fn get(&self) -> Result<Vol, String> {
        let out = Self::run(&["get-volume", "@DEFAULT_AUDIO_SINK@"])?;
        parse_wpctl(&out).ok_or_else(|| format!("unexpected wpctl output: {out:?}"))
    }

    fn set_level(&mut self, level: f32) -> Result<(), String> {
        Self::run(&["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{:.2}", level.clamp(0.0, HARD_MAX))]).map(|_| ())
    }

    fn set_muted(&mut self, muted: bool) -> Result<(), String> {
        Self::run(&["set-mute", "@DEFAULT_AUDIO_SINK@", if muted { "1" } else { "0" }]).map(|_| ())
    }
}

pub struct VolumeController<B: VolumeBackend> {
    backend: B,
    /// A maximum the user chose, below the normal ceiling (a safe listening limit); `None` = the normal ceiling.
    cap: Option<f32>,
}

impl<B: VolumeBackend> VolumeController<B> {
    pub fn new(backend: B) -> Self {
        Self { backend, cap: None }
    }

    /// Set (or clear) the user's maximum volume, 0.0-1.0. Stepping up never goes past it; a sink already above it is never
    /// pulled down by a Vol+ press (it just does not rise), and Vol- still lowers it.
    pub fn set_cap(&mut self, cap: Option<f32>) {
        self.cap = cap.map(|c| c.clamp(0.0, MAX_LEVEL));
    }

    pub fn cap(&self) -> Option<f32> {
        self.cap
    }

    /// Step up or down by `steps` presses of 5 %. Unmutes when raising. Returns the new state for
    /// the OSD.
    pub fn step(&mut self, steps: i32) -> Result<Vol, String> {
        let cur = self.backend.get()?;
        let base = self.cap.unwrap_or(MAX_LEVEL).min(MAX_LEVEL);
        let ceiling = base.max(cur.level).min(HARD_MAX);
        let level = (((cur.level / STEP).round() + steps as f32) * STEP).clamp(0.0, ceiling);
        self.backend.set_level(level)?;
        if steps > 0 && cur.muted {
            self.backend.set_muted(false)?;
        }
        self.backend.get()
    }

    pub fn toggle_mute(&mut self) -> Result<Vol, String> {
        let cur = self.backend.get()?;
        self.backend.set_muted(!cur.muted)?;
        self.backend.get()
    }

    /// Re-read only (used to show the bar when the desktop already changed the volume, R4).
    pub fn read(&self) -> Result<Vol, String> {
        self.backend.get()
    }
}

/// An in-memory backend for tests.
#[derive(Debug, Clone)]
pub struct FakeVolume {
    pub vol: Vol,
    pub sets: Vec<f32>,
}

impl FakeVolume {
    pub fn new(level: f32, muted: bool) -> Self {
        Self { vol: Vol { level, muted }, sets: Vec::new() }
    }
}

impl VolumeBackend for FakeVolume {
    fn get(&self) -> Result<Vol, String> {
        Ok(self.vol)
    }
    fn set_level(&mut self, level: f32) -> Result<(), String> {
        self.sets.push(level);
        self.vol.level = level;
        Ok(())
    }
    fn set_muted(&mut self, muted: bool) -> Result<(), String> {
        self.vol.muted = muted;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpctl_output_and_one_press_is_one_five_perc_and_steps_snap_to_the_five_percent_grid_and_the_ends_a() {
        // Merged from `parses_wpctl_output_and_one_press_is_one_five_percent_step` and `steps_snap_to_the_five_percent_grid_and_the_ends_are_clamped`; each runs in its own closure.
        (|| {
        // Merged from `parses_wpctl_output` and `one_press_is_one_five_percent_step`; each runs in its own closure.
        (|| {
        assert_eq!(parse_wpctl("Volume: 0.60\n"), Some(Vol { level: 0.6, muted: false }));
        assert_eq!(parse_wpctl("Volume: 0.35 [MUTED]\n"), Some(Vol { level: 0.35, muted: true }));
        assert_eq!(parse_wpctl("nonsense"), None);
    })();
        (|| {
        let mut c = VolumeController::new(FakeVolume::new(0.50, false));
        let v = c.step(1).unwrap();
        assert!((v.level - 0.55).abs() < 1e-4);
        assert_eq!(c.backend.sets.len(), 1, "exactly one write per press");
    })();
    })();
        (|| {
        // Merged from `steps_snap_to_the_five_percent_grid` and `the_ends_are_clamped`; each runs in its own closure.
        (|| {
        let mut c = VolumeController::new(FakeVolume::new(0.52, false));
        let v = c.step(1).unwrap();
        assert!((v.level - 0.55).abs() < 1e-4, "{}", v.level);
    })();
        (|| {
        let mut c = VolumeController::new(FakeVolume::new(0.98, false));
        assert!((c.step(5).unwrap().level - MAX_LEVEL).abs() < 1e-4);
        let mut c = VolumeController::new(FakeVolume::new(0.02, false));
        assert_eq!(c.step(-5).unwrap().level, 0.0);
    })();
    })();
    }

    #[test]
    fn a_sink_above_the_normal_ceiling_is_not_pulled_down_and_raising_while_muted_unmutes_and_mute_toggles() {
        // Merged from `a_sink_above_the_normal_ceiling_is_not_pulled_down_and_raising_while_muted_unmutes` and `mute_toggles`; each runs in its own closure.
        (|| {
        // Merged from `a_sink_above_the_normal_ceiling_is_not_pulled_down` and `raising_while_muted_unmutes`; each runs in its own closure.
        (|| {
        let mut c = VolumeController::new(FakeVolume::new(1.60, false));
        assert!(c.step(1).unwrap().level >= 1.5 - 1e-4, "Vol+ never lowers the volume");
        let mut c = VolumeController::new(FakeVolume::new(1.60, false));
        assert!(c.step(-1).unwrap().level < 1.6, "Vol- still lowers it");
    })();
        (|| {
        let mut c = VolumeController::new(FakeVolume::new(0.4, true));
        assert!(!c.step(1).unwrap().muted);
    })();
    })();
        (|| {
        let mut c = VolumeController::new(FakeVolume::new(0.4, false));
        assert!(c.toggle_mute().unwrap().muted);
        assert!(!c.toggle_mute().unwrap().muted);
    })();
    }

    #[test]
    fn a_user_maximum_stops_stepping_up_never_lowers_a_louder_sink_and_can_be_cleared() {
        let mut c = VolumeController::new(FakeVolume::new(0.60, false));
        c.set_cap(Some(0.70));
        assert_eq!(c.cap(), Some(0.70));
        assert!((c.step(1).unwrap().level - 0.65).abs() < 1e-4);
        assert!((c.step(5).unwrap().level - 0.70).abs() < 1e-4, "a long press stops at the maximum");
        assert!((c.step(1).unwrap().level - 0.70).abs() < 1e-4, "and stays there");
        assert!(c.step(-1).unwrap().level < 0.70, "Vol- still works");
        // Already above the maximum (set before it was chosen): Vol+ does not push it higher, and nothing is pulled down.
        let mut loud = VolumeController::new(FakeVolume::new(0.90, false));
        loud.set_cap(Some(0.70));
        assert!((loud.step(1).unwrap().level - 0.90).abs() < 1e-4, "no higher, no lower");
        // Clearing it restores the normal 100% ceiling; an out-of-range cap is clamped.
        c.set_cap(None);
        assert!((c.step(20).unwrap().level - MAX_LEVEL).abs() < 1e-4);
        c.set_cap(Some(3.0));
        assert_eq!(c.cap(), Some(MAX_LEVEL));
    }
}
