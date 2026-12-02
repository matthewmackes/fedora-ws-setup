//! What this box can decode, said plainly (W1162). The capability probe lives in Video (`profile::Capabilities`);
//! this turns its answers into the sentence About and Diagnostics show and the tallest picture worth asking for.
//! The T480 has no H.264 or HEVC hardware decode until RPM Fusion's Intel media driver is installed, and one 1080p
//! software stream costs about 77 % CPU, so the honest advice matters. Pure.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    pub h264_hw: bool,
    pub hevc_hw: bool,
    pub av1_hw: bool,
    /// An Intel GPU is present (so the media driver would help).
    pub intel_gpu: bool,
    /// The Intel media driver (iHD) is installed.
    pub media_driver: bool,
}

/// The tallest picture to request: 720p with no hardware decode, 1080p with H.264 in hardware, 2160p with HEVC or AV1.
pub fn max_height(c: &Caps) -> u32 {
    if c.hevc_hw || c.av1_hw {
        2160
    } else if c.h264_hw {
        1080
    } else {
        720
    }
}

/// One line for About / Diagnostics.
pub fn summary(c: &Caps) -> String {
    let mut hw = Vec::new();
    if c.h264_hw {
        hw.push("H.264");
    }
    if c.hevc_hw {
        hw.push("HEVC");
    }
    if c.av1_hw {
        hw.push("AV1");
    }
    if hw.is_empty() {
        "Video decodes in software (no hardware decoder)".to_string()
    } else {
        format!("Hardware decoding: {}", hw.join(", "))
    }
}

/// What to do about it, when there is something to do.
pub fn advice(c: &Caps) -> Option<&'static str> {
    if c.h264_hw {
        return None;
    }
    if c.intel_gpu && !c.media_driver {
        Some("Install the Intel media driver to decode H.264 and HEVC in hardware.")
    } else {
        Some("Pictures are limited to 720p to keep playback smooth.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOFT: Caps = Caps { h264_hw: false, hevc_hw: false, av1_hw: false, intel_gpu: true, media_driver: false };

    #[test]
    fn the_picture_limit_follows_what_the_hardware_can_do() {
        assert_eq!(max_height(&SOFT), 720);
        assert_eq!(max_height(&Caps { h264_hw: true, ..SOFT }), 1080);
        assert_eq!(max_height(&Caps { h264_hw: true, hevc_hw: true, ..SOFT }), 2160);
        assert_eq!(max_height(&Caps { av1_hw: true, ..SOFT }), 2160);
    }

    #[test]
    fn the_summary_names_the_hardware_decoders_or_says_software() {
        assert_eq!(summary(&SOFT), "Video decodes in software (no hardware decoder)");
        assert_eq!(summary(&Caps { h264_hw: true, hevc_hw: true, ..SOFT }), "Hardware decoding: H.264, HEVC");
    }

    #[test]
    fn a_t480_without_the_driver_is_told_how_to_fix_it() {
        assert_eq!(advice(&SOFT), Some("Install the Intel media driver to decode H.264 and HEVC in hardware."));
        assert_eq!(advice(&Caps { intel_gpu: false, ..SOFT }), Some("Pictures are limited to 720p to keep playback smooth."));
        assert_eq!(advice(&Caps { intel_gpu: true, media_driver: true, ..SOFT }), Some("Pictures are limited to 720p to keep playback smooth."), "driver present but still no hardware decode");
        assert_eq!(advice(&Caps { h264_hw: true, ..SOFT }), None);
    }
}
