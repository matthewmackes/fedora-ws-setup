//! Headphone crossfeed (W1031): on speakers each ear hears both channels; on headphones it does not, which makes hard-panned
//! stereo tiring. Crossfeed mixes a softened, slightly delayed copy of each channel into the other, as Bauer/Chu Moy/Meier
//! do. Pure DSP on interleaved stereo f32; the presets use those designs' published cut-off and feed level.

use std::f64::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Off,
    /// 700 Hz, 4.5 dB (the Bauer default).
    Light,
    /// 700 Hz, 6 dB (Chu Moy).
    Medium,
    /// 650 Hz, 9.5 dB (Jan Meier, the strongest blend).
    Strong,
}

impl Profile {
    pub fn label(self) -> &'static str {
        match self {
            Profile::Off => "Off",
            Profile::Light => "Light",
            Profile::Medium => "Medium",
            Profile::Strong => "Strong",
        }
    }

    pub fn next(self) -> Profile {
        match self {
            Profile::Off => Profile::Light,
            Profile::Light => Profile::Medium,
            Profile::Medium => Profile::Strong,
            Profile::Strong => Profile::Off,
        }
    }

    /// (cut-off Hz, feed level dB) or `None` when off.
    pub fn params(self) -> Option<(f64, f64)> {
        match self {
            Profile::Off => None,
            Profile::Light => Some((700.0, 4.5)),
            Profile::Medium => Some((700.0, 6.0)),
            Profile::Strong => Some((650.0, 9.5)),
        }
    }
}

const DELAY_MS: f64 = 0.3;

#[derive(Debug, Clone)]
pub struct Crossfeed {
    profile: Profile,
    rate: f64,
    /// One-pole low-pass coefficient and the cross gain (linear), and the direct-path gain that keeps a centred signal level.
    alpha: f64,
    feed: f64,
    direct: f64,
    lp: [f64; 2],
    delay: Vec<[f64; 2]>,
    pos: usize,
}

impl Crossfeed {
    pub fn new(rate: f64) -> Self {
        let mut c = Self { profile: Profile::Off, rate: rate.max(8000.0), alpha: 0.0, feed: 0.0, direct: 1.0, lp: [0.0; 2], delay: vec![], pos: 0 };
        c.configure();
        c
    }

    pub fn set_rate(&mut self, rate: f64) {
        self.rate = rate.max(8000.0);
        self.configure();
    }

    pub fn set_profile(&mut self, p: Profile) {
        self.profile = p;
        self.configure();
    }

    pub fn profile(&self) -> Profile {
        self.profile
    }

    fn configure(&mut self) {
        let n = ((DELAY_MS / 1000.0 * self.rate).round() as usize).max(1);
        self.delay = vec![[0.0; 2]; n];
        self.pos = 0;
        self.lp = [0.0; 2];
        match self.profile.params() {
            None => {
                self.alpha = 0.0;
                self.feed = 0.0;
                self.direct = 1.0;
            }
            Some((fc, db)) => {
                self.alpha = 1.0 - (-2.0 * PI * fc / self.rate).exp();
                self.feed = 10f64.powf(-db / 20.0);
                // A centred (mono) signal gains 1 + feed at low frequencies; scale it back so loudness does not jump.
                self.direct = 1.0 / (1.0 + self.feed);
                self.feed *= self.direct;
            }
        }
    }

    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        if self.profile == Profile::Off {
            return;
        }
        for frame in samples.chunks_exact_mut(2) {
            let (l, r) = (frame[0] as f64, frame[1] as f64);
            // Soften each channel, then delay it on its way to the other ear.
            self.lp[0] += self.alpha * (l - self.lp[0]);
            self.lp[1] += self.alpha * (r - self.lp[1]);
            let old = self.delay[self.pos];
            self.delay[self.pos] = [self.lp[0], self.lp[1]];
            self.pos = (self.pos + 1) % self.delay.len();
            frame[0] = (l * self.direct + old[1] * self.feed) as f32;
            frame[1] = (r * self.direct + old[0] * self.feed) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f64, rate: f64, n: usize, left: f32, right: f32) -> Vec<f32> {
        (0..n).flat_map(|i| { let s = (2.0 * PI * freq * i as f64 / rate).sin() as f32; [s * left, s * right] }).collect()
    }

    fn rms(v: &[f32], ch: usize) -> f64 {
        let s: Vec<f64> = v.chunks_exact(2).skip(v.len() / 4).map(|f| f[ch] as f64).collect();
        (s.iter().map(|x| x * x).sum::<f64>() / s.len() as f64).sqrt()
    }

    #[test]
    fn off_changes_nothing() {
        let mut c = Crossfeed::new(48000.0);
        let original = tone(440.0, 48000.0, 4800, 1.0, 0.3);
        let mut a = original.clone();
        c.process_interleaved(&mut a);
        assert_eq!(a, original);
    }

    #[test]
    fn a_hard_left_low_tone_leaks_into_the_right_ear_by_about_the_feed_level_and_highs_barely() {
        for (p, db) in [(Profile::Light, 4.5), (Profile::Medium, 6.0), (Profile::Strong, 9.5)] {
            let mut c = Crossfeed::new(48000.0);
            c.set_profile(p);
            let mut low = tone(100.0, 48000.0, 48000, 1.0, 0.0);
            c.process_interleaved(&mut low);
            let leak_db = 20.0 * (rms(&low, 1) / rms(&low, 0)).log10();
            assert!((leak_db + db).abs() < 1.0, "{p:?}: low tone leaks at {leak_db:.1} dB, expected about -{db}");
            let mut c = Crossfeed::new(48000.0);
            c.set_profile(p);
            let mut high = tone(8000.0, 48000.0, 48000, 1.0, 0.0);
            c.process_interleaved(&mut high);
            let hi_db = 20.0 * (rms(&high, 1) / rms(&high, 0)).log10();
            assert!(hi_db < leak_db - 10.0, "{p:?}: highs leak less than lows ({hi_db:.1} vs {leak_db:.1})");
        }
    }

    #[test]
    fn a_centred_signal_keeps_its_loudness_and_nothing_goes_wrong_with_silence_or_a_rate_change() {
        let mut c = Crossfeed::new(44100.0);
        c.set_profile(Profile::Strong);
        let mut mono = tone(200.0, 44100.0, 44100, 0.5, 0.5);
        let before = rms(&mono, 0);
        c.process_interleaved(&mut mono);
        let after = rms(&mono, 0);
        assert!((20.0 * (after / before).log10()).abs() < 0.7, "{before} -> {after}");
        let mut fresh = Crossfeed::new(44100.0);
        fresh.set_profile(Profile::Strong);
        let mut silence = vec![0.0f32; 2000];
        fresh.process_interleaved(&mut silence);
        assert!(silence.iter().all(|s| *s == 0.0));
        c.set_rate(96000.0);
        let mut x = tone(1000.0, 96000.0, 1000, 1.0, -1.0);
        c.process_interleaved(&mut x);
        assert!(x.iter().all(|s| s.is_finite()));
        assert_eq!((Profile::Off.next(), Profile::Strong.next()), (Profile::Light, Profile::Off));
    }
}
