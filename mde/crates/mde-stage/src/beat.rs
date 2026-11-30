//! Beat and tempo from the spectrum (no audio decoding needed): an onset is a jump of the low-frequency energy well above its
//! recent average. The `pulse` is 1.0 on an onset and decays back to 0.0; the tempo is the median gap between onsets.
//! Pure and deterministic: feed it (time, bass energy) samples.

/// Seconds between onsets: no more than three beats a second, the accessibility limit for flashing (W1070).
const MIN_GAP: f64 = 0.34;
const WINDOW: usize = 43; // samples in the running average (about a second at 40 Hz)
const RATIO: f32 = 1.35; // how far above the average counts as a beat
const KEEP_ONSETS: usize = 12;
const DECAY_PER_SEC: f32 = 3.5;

#[derive(Debug, Clone, Default)]
pub struct BeatTracker {
    history: Vec<f32>,
    onsets: Vec<f64>,
    pulse: f32,
    last_t: Option<f64>,
}

impl BeatTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one sample: the time (seconds) and the low-frequency energy (0.0-1.0). Returns the pulse (1.0 on a beat).
    pub fn update(&mut self, t: f64, bass: f32) -> f32 {
        if let Some(prev) = self.last_t {
            self.pulse = (self.pulse - ((t - prev) as f32) * DECAY_PER_SEC).max(0.0);
        }
        self.last_t = Some(t);
        let avg = if self.history.is_empty() { 0.0 } else { self.history.iter().sum::<f32>() / self.history.len() as f32 };
        let last_onset = self.onsets.last().copied();
        if self.history.len() >= 8 && bass > 0.08 && bass > avg * RATIO && last_onset.is_none_or(|o| t - o >= MIN_GAP) {
            self.onsets.push(t);
            if self.onsets.len() > KEEP_ONSETS {
                self.onsets.remove(0);
            }
            self.pulse = 1.0;
        }
        self.history.push(bass);
        if self.history.len() > WINDOW {
            self.history.remove(0);
        }
        self.pulse
    }

    pub fn pulse(&self) -> f32 {
        self.pulse
    }

    /// Beats per minute from the median gap between recent onsets, when there are enough of them and the result is plausible.
    pub fn bpm(&self) -> Option<f32> {
        if self.onsets.len() < 4 {
            return None;
        }
        let mut gaps: Vec<f64> = self.onsets.windows(2).map(|w| w[1] - w[0]).collect();
        gaps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = gaps[gaps.len() / 2];
        let mut bpm = 60.0 / median;
        // Fold octave errors (a beat counted twice or half) into a normal range.
        while bpm < 60.0 {
            bpm *= 2.0;
        }
        while bpm > 180.0 {
            bpm /= 2.0;
        }
        Some(bpm as f32)
    }

    /// Forget everything (a new track).
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kick drum at `bpm` sampled at 40 Hz: a short burst of bass on each beat, quiet in between.
    fn feed(bpm: f64, seconds: f64) -> BeatTracker {
        let mut b = BeatTracker::new();
        let beat = 60.0 / bpm;
        let mut t = 0.0;
        while t < seconds {
            let phase = (t % beat) / beat;
            let bass = if phase < 0.12 { 0.9 } else { 0.15 };
            b.update(t, bass);
            t += 1.0 / 40.0;
        }
        b
    }

    #[test]
    fn a_steady_kick_is_found_at_its_tempo_and_the_pulse_peaks_on_the_beat_and_decays() {
        for bpm in [90.0, 120.0, 140.0] {
            let b = feed(bpm, 12.0);
            let got = b.bpm().unwrap_or_else(|| panic!("no tempo found at {bpm}"));
            assert!((got as f64 - bpm).abs() < 4.0, "{bpm} bpm read as {got}");
        }
        let mut b = BeatTracker::new();
        for i in 0..40 {
            b.update(i as f64 / 40.0, 0.1);
        }
        assert_eq!(b.update(1.0, 0.95), 1.0, "a jump in the bass is a beat");
        let later = b.update(1.2, 0.1);
        assert!(later < 0.4 && later > 0.0, "the pulse fades: {later}");
        assert_eq!(b.update(3.0, 0.1), 0.0, "and is gone before the next beat");
    }

    #[test]
    fn silence_and_flat_noise_give_no_beats_and_no_tempo_and_a_reset_forgets() {
        let mut b = BeatTracker::new();
        for i in 0..400 {
            b.update(i as f64 / 40.0, 0.0);
        }
        assert_eq!((b.pulse(), b.bpm()), (0.0, None));
        let mut flat = BeatTracker::new();
        for i in 0..400 {
            flat.update(i as f64 / 40.0, 0.5);
        }
        assert_eq!(flat.bpm(), None, "a constant level has no beat");
        let mut k = feed(120.0, 8.0);
        assert!(k.bpm().is_some());
        k.reset();
        assert_eq!(k.bpm(), None);
    }

    #[test]
    fn beats_closer_than_the_minimum_gap_are_one_beat_and_double_time_folds_into_range() {
        let b = feed(240.0, 10.0);
        let bpm = b.bpm().unwrap_or(0.0);
        assert!((60.0..=180.0).contains(&bpm), "folded into a normal range: {bpm}");
        let slow = feed(50.0, 20.0);
        if let Some(v) = slow.bpm() {
            assert!((60.0..=180.0).contains(&v), "{v}");
        }
    }

    #[test]
    fn never_more_than_three_beats_a_second_whatever_the_music_does() {
        let mut b = BeatTracker::new();
        let mut beats = 0;
        let mut was = 0.0;
        // A bass hit every 100 ms (600 bpm of kicks) for ten seconds.
        for i in 0..400 {
            let t = i as f64 / 40.0;
            let bass = if i % 4 == 0 { 0.95 } else { 0.1 };
            let p = b.update(t, bass);
            if p >= 1.0 && was < 1.0 {
                beats += 1;
            }
            was = p;
        }
        assert!(beats <= 30, "{beats} beats in ten seconds");
        assert!(beats >= 10, "it still follows the music: {beats}");
    }
}
