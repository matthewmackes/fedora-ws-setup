//! W867: automatic quality. The cap comes from what this machine decodes (hardware vs software)
//! and from measured throughput; a manual choice always wins.

use crate::profile::Capabilities;
use crate::settings::QUALITY_PRESETS;

/// Index into `QUALITY_PRESETS` of "Original".
pub const ORIGINAL: usize = 0;

#[derive(Debug, Clone, PartialEq)]
pub struct QualityInput {
    /// Tallest picture this machine decodes smoothly (0 = no limit known).
    pub max_height: u32,
    pub throughput_bps: Option<u64>,
    pub on_lan: bool,
}

/// Software decoding of H.264/HEVC on a ULV laptop drops frames above 720p, so without a hardware
/// decoder the auto choice stays at 720p. With one, 1080p (4K only when the hardware lists AV1/HEVC
/// and the link is fast).
pub fn max_height_from_caps(c: &Capabilities) -> u32 {
    let hw = |codec: &str| c.video_hw.contains(codec);
    if hw("h264") || hw("hevc") || hw("av1") || hw("vp9") {
        if hw("hevc") || hw("av1") { 2160 } else { 1080 }
    } else {
        720
    }
}

/// The preset the player should use. `manual` (a Settings override) wins; otherwise the best preset
/// within the decoder height cap and 70 % of measured throughput.
pub fn auto_preset(i: &QualityInput) -> usize {
    let budget = i.throughput_bps.map(|t| t * 7 / 10);
    let mut best: Option<usize> = None;
    for (idx, (_, bits, height)) in QUALITY_PRESETS.iter().enumerate() {
        if idx == ORIGINAL {
            continue;
        }
        let within_height = i.max_height == 0 || *height <= i.max_height;
        let within_rate = budget.map(|b| *bits <= b).unwrap_or(true);
        // Presets run from high to low quality: the first that fits is the best.
        if within_height && within_rate {
            best = Some(idx);
            break;
        }
    }
    // Original only when the link is a fast LAN and the decoder is unlimited-ish.
    if i.on_lan && i.max_height >= 2160 && budget.map(|b| b >= 80_000_000).unwrap_or(false) {
        return ORIGINAL;
    }
    best.unwrap_or(QUALITY_PRESETS.len() - 1)
}

pub fn effective(manual: Option<usize>, i: &QualityInput) -> usize {
    manual.filter(|m| *m < QUALITY_PRESETS.len()).unwrap_or_else(|| auto_preset(i))
}

/// Exponential moving average of download speed from finished segment/chunk fetches.
#[derive(Debug, Default)]
pub struct ThroughputMeter {
    bps: Option<f64>,
}

impl ThroughputMeter {
    pub fn record(&mut self, bytes: u64, millis: u64) {
        if millis == 0 || bytes == 0 {
            return;
        }
        let sample = bytes as f64 * 8000.0 / millis as f64;
        self.bps = Some(match self.bps {
            Some(old) => old * 0.7 + sample * 0.3,
            None => sample,
        });
    }

    pub fn bps(&self) -> Option<u64> {
        self.bps.map(|b| b as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(h: u32, t: Option<u64>, lan: bool) -> QualityInput {
        QualityInput { max_height: h, throughput_bps: t, on_lan: lan }
    }

    #[test]
    fn software_decode_stays_at_720p_and_hardware_h264_allows_1080p_and_hevc_allows_4k() {
        // Merged from `software_decode_stays_at_720p` and `hardware_h264_allows_1080p_and_hevc_allows_4k`; each runs in its own closure.
        (|| {
        let c = Capabilities::from_factories(&["avdec_h264", "avdec_h265"]);
        assert_eq!(max_height_from_caps(&c), 720);
        let p = auto_preset(&input(720, None, true));
        assert_eq!(QUALITY_PRESETS[p].2, 720);
    })();
        (|| {
        assert_eq!(max_height_from_caps(&Capabilities::from_factories(&["vah264dec"])), 1080);
        assert_eq!(max_height_from_caps(&Capabilities::from_factories(&["vah265dec", "vah264dec"])), 2160);
    })();
    }

    #[test]
    fn a_slow_link_lowers_the_choice_and_nothing_fits_picks_the_lowest() {
        // Merged from `a_slow_link_lowers_the_choice` and `nothing_fits_picks_the_lowest`; each runs in its own closure.
        (|| {
        let fast = auto_preset(&input(1080, Some(100_000_000), false));
        let slow = auto_preset(&input(1080, Some(3_000_000), false));
        assert!(QUALITY_PRESETS[slow].1 < QUALITY_PRESETS[fast].1);
        assert!(QUALITY_PRESETS[slow].1 <= 2_100_000, "within 70 % of 3 Mbps");
    })();
        (|| {
        assert_eq!(auto_preset(&input(1080, Some(100_000), false)), QUALITY_PRESETS.len() - 1);
    })();
    }

    #[test]
    fn the_manual_override_always_wins_and_fast_lan_with_4k_hardware_plays_the_original() {
        // Merged from `the_manual_override_always_wins` and `fast_lan_with_4k_hardware_plays_the_original`; each runs in its own closure.
        (|| {
        let i = input(720, Some(1_000_000), false);
        assert_eq!(effective(Some(1), &i), 1);
        assert_eq!(effective(Some(99), &i), auto_preset(&i), "a stale index is ignored");
        assert_eq!(effective(None, &i), auto_preset(&i));
    })();
        (|| {
        assert_eq!(auto_preset(&input(2160, Some(500_000_000), true)), ORIGINAL);
        assert_ne!(auto_preset(&input(2160, Some(500_000_000), false)), ORIGINAL);
    })();
    }

    #[test]
    fn the_meter_smooths_samples() {
        let mut m = ThroughputMeter::default();
        assert_eq!(m.bps(), None);
        m.record(1_000_000, 1000);
        assert_eq!(m.bps(), Some(8_000_000));
        m.record(2_000_000, 1000);
        let b = m.bps().unwrap();
        assert!(b > 8_000_000 && b < 16_000_000);
        m.record(0, 10);
    }
}
