//! The EQ in Lean Back (W1030): the ten graphic bands of the engine (ISO octave centres, +-12 dB), edited with the remote.
//! Up/Down choose a row, Left/Right change the gain by half a dB, OK on the first row turns the EQ on or off and OK on the
//! last row flattens everything. The engine is a fixed-Q graphic EQ, not a parametric one (see W1030's note).
//! The settings are remembered per output device (`EqSetting`), so headphones and speakers each keep their own.

use ::leanback::screen::{Legend, Route, Screen};
use ::leanback::{Action, Effect};

pub const BANDS: usize = 10;
pub const STEP_DB: f64 = 0.5;
pub const GAIN_MAX: f64 = 12.0;
pub const GAIN_MIN: f64 = -12.0;
/// Band centres in Hz (the engine's own: `mde_media_core::eq::BAND_HZ`).
pub const HZ: [f64; BANDS] = [31.5, 63.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0];

pub fn hz_label(hz: f64) -> String {
    if hz >= 1000.0 { format!("{} kHz", hz / 1000.0) } else if hz.fract() == 0.0 { format!("{} Hz", hz as i64) } else { format!("{hz} Hz") }
}

/// A bar for a gain: the middle is 0 dB, filled blocks run to the left for a cut and to the right for a boost.
pub fn bar(gain: f64) -> String {
    const HALF: usize = 12;
    let cells = ((gain.clamp(GAIN_MIN, GAIN_MAX).abs() / GAIN_MAX) * HALF as f64).round() as usize;
    let mut s = String::new();
    for i in 0..HALF {
        s.push(if gain < 0.0 && i >= HALF - cells { '\u{2588}' } else { '\u{b7}' });
    }
    s.push('|');
    for i in 0..HALF {
        s.push(if gain > 0.0 && i < cells { '\u{2588}' } else { '\u{b7}' });
    }
    s
}

/// What is remembered for one output device.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EqSetting {
    pub bypass: bool,
    pub gains: [f64; BANDS],
}

impl EqSetting {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// A stored value, or `None` when it is missing or malformed (gains are clamped to the engine's range).
    pub fn from_json(s: &str) -> Option<Self> {
        let mut e: EqSetting = serde_json::from_str(s).ok()?;
        for g in e.gains.iter_mut() {
            *g = g.clamp(GAIN_MIN, GAIN_MAX);
        }
        Some(e)
    }
}

/// The history setting key for a device's EQ.
pub fn setting_key(device: Option<&str>) -> String {
    format!("lb_eq:{}", device.map(str::trim).filter(|d| !d.is_empty()).unwrap_or("default"))
}

pub struct EqPanel {
    gains: [f64; BANDS],
    bypass: bool,
    /// Row 0 = EQ on/off, 1..=10 the bands, 11 = flatten.
    cursor: usize,
}

const ROWS: usize = BANDS + 2;

impl EqPanel {
    pub fn new(gains: [f64; BANDS], bypass: bool) -> Self {
        Self { gains, bypass, cursor: 0 }
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn gains(&self) -> [f64; BANDS] {
        self.gains
    }

    pub fn bypass(&self) -> bool {
        self.bypass
    }

    pub fn setting(&self) -> EqSetting {
        EqSetting { bypass: self.bypass, gains: self.gains }
    }

    /// Apply a remembered setting (when the output device changes).
    pub fn set(&mut self, s: &EqSetting) {
        self.gains = s.gains;
        self.bypass = s.bypass;
    }

    /// The rows as text for the view.
    pub fn rows(&self) -> Vec<String> {
        let mut v = vec![format!("EQ  {}", if self.bypass { "OFF (bypassed)" } else { "ON" })];
        for (i, g) in self.gains.iter().enumerate() {
            v.push(format!("{:>7}  {:+5.1} dB  {}", hz_label(HZ[i]), g, bar(*g)));
        }
        v.push("Flatten all bands".into());
        v
    }

    fn adjust(&mut self, band: usize, delta: f64) -> Vec<Effect> {
        let g = ((self.gains[band] + delta) / STEP_DB).round() * STEP_DB;
        let g = g.clamp(GAIN_MIN, GAIN_MAX);
        if (g - self.gains[band]).abs() < 1e-9 {
            return vec![];
        }
        self.gains[band] = g;
        vec![Effect::Custom(format!("eq:band:{band}:{g}"))]
    }

    fn toggle(&mut self) -> Vec<Effect> {
        self.bypass = !self.bypass;
        vec![Effect::Custom(format!("eq:bypass:{}", self.bypass as u8))]
    }

    fn flatten(&mut self) -> Vec<Effect> {
        self.gains = [0.0; BANDS];
        vec![Effect::Custom("eq:flat".into())]
    }
}

impl Screen for EqPanel {
    fn route(&self) -> Route {
        Route::Other("eq".into())
    }

    fn handle(&mut self, action: Action, _now_ms: u64) -> Vec<Effect> {
        match action {
            Action::Up if self.cursor > 0 => {
                self.cursor -= 1;
                vec![]
            }
            Action::Down if self.cursor + 1 < ROWS => {
                self.cursor += 1;
                vec![]
            }
            Action::Left | Action::Right => {
                let dir = if action == Action::Right { 1.0 } else { -1.0 };
                match self.cursor {
                    0 => self.toggle(),
                    c if c <= BANDS => self.adjust(c - 1, dir * STEP_DB),
                    _ => vec![],
                }
            }
            Action::Ok => match self.cursor {
                0 => self.toggle(),
                c if c == ROWS - 1 => self.flatten(),
                _ => vec![],
            },
            // Volume keys still work while the panel is up.
            a => super::keys::global(a).filter(|e| matches!(e, Effect::VolumeStep(_) | Effect::VolumeMute)).into_iter().collect(),
        }
    }

    fn legend(&self) -> Legend {
        Legend::default()
    }

    fn focused(&self) -> Option<u32> {
        Some(self.cursor as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::leanback::testkit::Harness;

    #[test]
    fn labels_and_the_bar_read_correctly_at_the_ends_and_the_middle() {
        assert_eq!((hz_label(31.5), hz_label(63.0), hz_label(1000.0), hz_label(16000.0)), ("31.5 Hz".into(), "63 Hz".into(), "1 kHz".into(), "16 kHz".into()));
        let flat = bar(0.0);
        assert_eq!(flat.chars().filter(|c| *c == '\u{2588}').count(), 0);
        assert_eq!(flat.chars().count(), 25);
        let boost = bar(12.0);
        assert!(boost.ends_with(&"\u{2588}".repeat(12)) && boost.starts_with(&"\u{b7}".repeat(12)));
        let cut = bar(-6.0);
        assert_eq!(cut.chars().filter(|c| *c == '\u{2588}').count(), 6);
        assert!(cut.chars().nth(11) == Some('\u{2588}') && cut.chars().nth(5) == Some('\u{b7}'), "a cut fills toward the left from the middle");
        assert_eq!(bar(99.0), bar(12.0), "out of range is clamped");
    }

    #[test]
    fn up_down_choose_a_row_left_right_change_a_band_by_half_a_db_within_the_range_and_report_it() {
        let mut p = EqPanel::new([0.0; BANDS], false);
        let mut h = Harness::new(Box::new(EqPanel::new([0.0; BANDS], false)));
        h.run("Down Down Right Right Right");
        assert!(h.took(&Effect::Custom("eq:band:1:1.5".into())), "third press on band 2 (63 Hz) is +1.5 dB");
        // Direct model checks.
        p.cursor = 1;
        assert_eq!(p.handle(Action::Left, 0), vec![Effect::Custom("eq:band:0:-0.5".into())]);
        for _ in 0..40 {
            p.handle(Action::Right, 0);
        }
        assert_eq!(p.gains()[0], GAIN_MAX, "clamped at +12 dB");
        assert!(p.handle(Action::Right, 0).is_empty(), "nothing to report once at the limit");
    }

    #[test]
    fn ok_on_the_top_row_turns_the_eq_off_and_on_and_ok_on_the_last_row_flattens() {
        let mut p = EqPanel::new([3.0; BANDS], false);
        assert_eq!(p.handle(Action::Ok, 0), vec![Effect::Custom("eq:bypass:1".into())]);
        assert!(p.bypass() && p.rows()[0].contains("OFF"));
        assert_eq!(p.handle(Action::Right, 0), vec![Effect::Custom("eq:bypass:0".into())], "Left/Right on that row toggles too");
        for _ in 0..20 {
            p.handle(Action::Down, 0);
        }
        assert_eq!(p.cursor(), 11, "the cursor stops on the last row");
        assert_eq!(p.handle(Action::Ok, 0), vec![Effect::Custom("eq:flat".into())]);
        assert_eq!(p.gains(), [0.0; BANDS]);
        assert_eq!(p.rows().len(), 12);
    }

    #[test]
    fn a_remembered_setting_round_trips_is_clamped_and_keys_per_device() {
        let s = EqSetting { bypass: true, gains: [1.5, -3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 12.0] };
        assert_eq!(EqSetting::from_json(&s.to_json()), Some(s.clone()));
        let wild = r#"{"bypass":false,"gains":[99,-99,0,0,0,0,0,0,0,0]}"#;
        let c = EqSetting::from_json(wild).unwrap();
        assert_eq!((c.gains[0], c.gains[1]), (GAIN_MAX, GAIN_MIN));
        assert_eq!((EqSetting::from_json("nonsense"), EqSetting::from_json(r#"{"bypass":true,"gains":[1,2]}"#)), (None, None));
        assert_eq!(setting_key(Some("USB DAC")), "lb_eq:USB DAC");
        assert_eq!((setting_key(None), setting_key(Some("  "))), ("lb_eq:default".to_string(), "lb_eq:default".to_string()));
        let mut p = EqPanel::new([0.0; BANDS], false);
        p.set(&s);
        assert_eq!((p.bypass(), p.gains()[9]), (true, 12.0));
    }
}
