//! Level meters (W1032): sample peak, RMS and true peak of the audio that leaves the DSP chain, in dB. True peak is the highest the
//! reconstructed waveform reaches between the samples, found by 4x oversampling with a windowed-sinc interpolator (the method
//! ITU-R BS.1770 describes), so a signal whose samples read -3 dBFS but whose waveform touches 0 dBTP is reported honestly.
//! Pure, so it is proven on generated tones.

use std::f64::consts::PI;

const OVERSAMPLE: usize = 4;
const TAPS_PER_PHASE: usize = 12;
/// The lowest level reported (silence).
pub const FLOOR_DB: f32 = -120.0;

fn to_db(linear: f64) -> f32 {
    if linear <= 1e-6 { FLOOR_DB } else { (20.0 * linear.log10()) as f32 }
}

/// One interval's reading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub peak_db: f32,
    pub true_peak_db: f32,
    pub rms_db: f32,
}

#[derive(Debug, Clone)]
pub struct Meter {
    /// `phases[p][k]`: the interpolation filter for the p-th in-between point (p = 1..OVERSAMPLE-1; phase 0 is the sample itself).
    phases: Vec<[f64; TAPS_PER_PHASE]>,
    /// The last TAPS_PER_PHASE samples of each channel, newest last.
    history: Vec<[f64; TAPS_PER_PHASE]>,
    peak: f64,
    true_peak: f64,
    sum_sq: f64,
    count: u64,
}

impl Default for Meter {
    fn default() -> Self {
        Self::new()
    }
}

impl Meter {
    pub fn new() -> Self {
        // Windowed sinc, centred between samples: for phase p the offset from the middle of the 12 taps is (k - 5.5 - p/4).
        let mut phases = Vec::new();
        for p in 1..OVERSAMPLE {
            let frac = p as f64 / OVERSAMPLE as f64;
            let mut taps = [0.0f64; TAPS_PER_PHASE];
            for (k, t) in taps.iter_mut().enumerate() {
                // Distance from the interpolation point to tap k, where the point lies `frac` after tap index 5 (the newest-but-6).
                let x = (TAPS_PER_PHASE as f64 / 2.0 - 1.0 + frac) - k as f64;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { (PI * x).sin() / (PI * x) };
                let w = 0.5 * (1.0 + (PI * x / (TAPS_PER_PHASE as f64 / 2.0)).cos()); // Hann window
                *t = sinc * if x.abs() < TAPS_PER_PHASE as f64 / 2.0 { w } else { 0.0 };
            }
            // Unity gain at DC for each phase.
            let sum: f64 = taps.iter().sum();
            if sum.abs() > 1e-9 {
                taps.iter_mut().for_each(|t| *t /= sum);
            }
            phases.push(taps);
        }
        Self { phases, history: vec![], peak: 0.0, true_peak: 0.0, sum_sq: 0.0, count: 0 }
    }

    /// Measure interleaved f32 samples.
    pub fn process_interleaved(&mut self, samples: &[f32], channels: usize) {
        let ch = channels.max(1);
        if self.history.len() != ch {
            self.history = vec![[0.0; TAPS_PER_PHASE]; ch];
        }
        for frame in samples.chunks_exact(ch) {
            for (c, s) in frame.iter().enumerate() {
                let v = *s as f64;
                let a = v.abs();
                self.peak = self.peak.max(a);
                self.true_peak = self.true_peak.max(a);
                self.sum_sq += v * v;
                let h = &mut self.history[c];
                h.rotate_left(1);
                h[TAPS_PER_PHASE - 1] = v;
                // The in-between points between the middle two samples of the window (delayed by half the filter length).
                for taps in &self.phases {
                    let y: f64 = taps.iter().zip(h.iter()).map(|(t, x)| t * x).sum();
                    self.true_peak = self.true_peak.max(y.abs());
                }
            }
            self.count += ch as u64;
        }
    }

    /// The reading since the last call (or since the start), then start a fresh interval. `None` when no audio went through.
    pub fn take(&mut self) -> Option<Reading> {
        if self.count == 0 {
            return None;
        }
        let r = Reading { peak_db: to_db(self.peak), true_peak_db: to_db(self.true_peak.max(self.peak)), rms_db: to_db((self.sum_sq / self.count as f64).sqrt()) };
        self.peak = 0.0;
        self.true_peak = 0.0;
        self.sum_sq = 0.0;
        self.count = 0;
        Some(r)
    }

    /// Forget everything (a new track).
    pub fn reset(&mut self) {
        self.history.iter_mut().for_each(|h| *h = [0.0; TAPS_PER_PHASE]);
        self.peak = 0.0;
        self.true_peak = 0.0;
        self.sum_sq = 0.0;
        self.count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, rate: f64, amp: f64, phase: f64, frames: usize, channels: usize) -> Vec<f32> {
        (0..frames).flat_map(|i| { let v = (amp * (2.0 * PI * freq * i as f64 / rate + phase).sin()) as f32; std::iter::repeat(v).take(channels) }).collect()
    }

    #[test]
    fn a_half_scale_sine_reads_minus_six_dbfs_peak_and_minus_nine_rms() {
        let mut m = Meter::new();
        m.process_interleaved(&sine(1000.0, 48000.0, 0.5, 0.0, 48000, 2), 2);
        let r = m.take().unwrap();
        assert!((r.peak_db + 6.02).abs() < 0.02, "peak {}", r.peak_db);
        assert!((r.rms_db + 9.03).abs() < 0.05, "rms {}", r.rms_db);
        assert!((r.true_peak_db - r.peak_db).abs() < 0.3, "a low tone has its true peak at its sample peak: {} vs {}", r.true_peak_db, r.peak_db);
    }

    #[test]
    fn full_scale_reads_zero_dbfs_and_silence_reads_the_floor_and_nothing_measured_is_none() {
        let mut m = Meter::new();
        assert!(m.take().is_none());
        m.process_interleaved(&sine(440.0, 44100.0, 1.0, std::f64::consts::FRAC_PI_2, 44100, 1), 1);
        assert!(m.take().unwrap().peak_db.abs() < 0.01);
        m.process_interleaved(&vec![0.0; 2000], 2);
        let r = m.take().unwrap();
        assert_eq!((r.peak_db, r.true_peak_db, r.rms_db), (FLOOR_DB, FLOOR_DB, FLOOR_DB));
        assert!(m.take().is_none(), "the interval restarts after a reading");
    }

    #[test]
    fn a_tone_at_a_quarter_of_the_sample_rate_hides_its_peak_between_samples_and_true_peak_finds_it() {
        // 11.025 kHz at 44.1 kHz with a 45-degree phase: every sample is +-0.707 (-3.01 dBFS) but the waveform reaches 1.0.
        let mut m = Meter::new();
        m.process_interleaved(&sine(11025.0, 44100.0, 1.0, std::f64::consts::FRAC_PI_4, 4410, 2), 2);
        let r = m.take().unwrap();
        assert!((r.peak_db + 3.01).abs() < 0.05, "sample peak {}", r.peak_db);
        assert!(r.true_peak_db > -0.8 && r.true_peak_db < 0.6, "true peak {} dBTP should be near 0", r.true_peak_db);
        assert!(r.true_peak_db > r.peak_db + 2.0, "it finds what the samples hide");
    }

    #[test]
    fn channels_are_measured_together_and_a_reset_starts_clean() {
        let mut m = Meter::new();
        let mut stereo = vec![0.0f32; 2000];
        for i in (1..2000).step_by(2) {
            stereo[i] = 0.25; // only the right channel carries signal
        }
        m.process_interleaved(&stereo, 2);
        assert!((m.take().unwrap().peak_db + 12.04).abs() < 0.05);
        m.process_interleaved(&sine(1000.0, 48000.0, 0.9, 0.0, 4800, 2), 2);
        m.reset();
        assert!(m.take().is_none());
        // A mono stream after a stereo one is handled (the history is resized).
        m.process_interleaved(&sine(1000.0, 48000.0, 0.5, 0.0, 480, 1), 1);
        assert!(m.take().unwrap().peak_db < -5.9);
    }
}
