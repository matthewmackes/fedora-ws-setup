//! The "boop": a short, soft tone when a channel is selected or changed (a station, a Live TV channel, Channel Up/Down).
//! The sound is synthesised here (nothing to ship): a quick rise from 330 to 440 Hz with a gentle decay and a touch of second
//! harmonic, faded at both ends so it never clicks. It is a clear "woo" (a rise then a gentle fall, about a quarter of a second)
//! and loud enough to be heard over the media, which dips while it sounds (`HostMedia::duck_for_cue`).

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const RATE: u32 = 44_100;
/// Peak level of the tone, out of 1.0: clearly audible over music and video (the media dips under it).
pub const LEVEL: f32 = 0.60;
pub const MS: u32 = 260;

/// The tone as 16-bit mono samples.
pub fn samples() -> Vec<i16> {
    let n = (RATE * MS / 1000) as usize;
    let mut phase = 0.0f64;
    (0..n)
        .map(|i| {
            let t = i as f64 / RATE as f64;
            let p = i as f64 / n as f64;
            // "Woo": the pitch rises from 300 to 520 Hz over the first 110 ms, then settles back to 430 Hz.
            let freq = if t < 0.110 { 300.0 + 220.0 * (t / 0.110) } else { 520.0 - 90.0 * ((t - 0.110) / 0.150).min(1.0) };
            phase += 2.0 * std::f64::consts::PI * freq / RATE as f64;
            let tone = phase.sin() + 0.18 * (2.0 * phase).sin();
            // Fade in over 6 ms, exponential decay, and a short fade to zero at the very end.
            let attack = (t / 0.006).min(1.0);
            let decay = (-p * 2.6).exp();
            let tail = ((1.0 - p) / 0.08).min(1.0);
            (tone * attack * decay * tail * LEVEL as f64 / 1.18 * 32767.0) as i16
        })
        .collect()
}

/// The tone as a WAV file's bytes.
pub fn wav() -> Vec<u8> {
    let data = samples();
    let bytes = (data.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&bytes.to_le_bytes());
    for s in data {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

static FILE: OnceLock<Option<PathBuf>> = OnceLock::new();
static LAST: Mutex<Option<Instant>> = Mutex::new(None);
static ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_enabled(on: bool) {
    ENABLED.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn file() -> Option<&'static PathBuf> {
    FILE.get_or_init(|| {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let path = dir.join("mde-leanback-boop.wav");
        std::fs::write(&path, wav()).ok().map(|_| path)
    })
    .as_ref()
}

/// Play the boop (returns at once). Presses closer than 120 ms apart make one sound, so flicking through channels is a
/// run of boops, not a smear.
pub fn boop() {
    if !ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    {
        let Ok(mut last) = LAST.lock() else { return };
        if last.is_some_and(|t| t.elapsed() < Duration::from_millis(120)) {
            return;
        }
        *last = Some(Instant::now());
    }
    let Some(path) = file() else { return };
    let uri = format!("file://{}", path.display());
    std::thread::spawn(move || {
        use gstreamer::prelude::*;
        let Ok(play) = gstreamer::ElementFactory::make("playbin").property("uri", uri.as_str()).build() else { return };
        play.set_property_from_str("flags", "audio");
        if play.set_state(gstreamer::State::Playing).is_err() {
            return;
        }
        if let Some(bus) = play.bus() {
            let _ = bus.timed_pop_filtered(gstreamer::ClockTime::from_seconds(2), &[gstreamer::MessageType::Eos, gstreamer::MessageType::Error]);
        }
        let _ = play.set_state(gstreamer::State::Null);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boop_is_short_clear_and_starts_and_ends_at_silence() {
        let s = samples();
        assert_eq!(s.len(), (RATE * MS / 1000) as usize);
        let peak = s.iter().map(|v| v.unsigned_abs()).max().unwrap() as f32 / 32767.0;
        assert!(peak > 0.4 && peak <= LEVEL + 0.01, "peak {peak}: clearly audible");
        assert!(s[0].abs() < 200 && s[s.len() - 1].abs() < 200, "no click at either end: {} {}", s[0], s[s.len() - 1]);
        // It decays: the last third is much quieter than the first third.
        let third = s.len() / 3;
        let energy = |a: &[i16]| a.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
        assert!(energy(&s[2 * third..]) < energy(&s[..third]) * 0.25);
    }

    #[test]
    fn the_wav_has_a_valid_header_for_mono_16_bit() {
        let w = wav();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..12], b"WAVE");
        assert_eq!(u16::from_le_bytes([w[20], w[21]]), 1, "PCM");
        assert_eq!(u16::from_le_bytes([w[22], w[23]]), 1, "mono");
        assert_eq!(u32::from_le_bytes([w[24], w[25], w[26], w[27]]), RATE);
        assert_eq!(w.len(), 44 + samples().len() * 2);
    }
}
