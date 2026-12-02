//! What this box can decode in hardware, for Diagnostics (W1155/W1162): `vainfo` lists the VA-API profiles the GPU driver
//! offers; a profile with a `VAEntrypointVLD` entry is hardware *decode*. Parsing is pure and fixture-tested (the fixture is
//! the test box's real output); [`probe`] runs `vainfo` with a time limit and never fails.

use leanback::decode::Caps;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// From `vainfo` output: hardware decode for H.264, HEVC and AV1, and whether it is Intel's media driver. `intel_gpu` says an
/// Intel GPU is present at all (read from sysfs by the caller), so the advice can mention the driver that would help.
pub fn parse_vainfo(text: &str, intel_gpu: bool) -> Caps {
    let decodes = |profile_prefix: &str| text.lines().any(|l| {
        let l = l.trim();
        l.starts_with(profile_prefix) && l.contains("VAEntrypointVLD")
    });
    Caps { h264_hw: decodes("VAProfileH264"), hevc_hw: decodes("VAProfileHEVC"), av1_hw: decodes("VAProfileAV1"), intel_gpu, media_driver: text.contains("Intel iHD driver") }
}

/// Is an Intel GPU present? (PCI vendor 0x8086 on any DRM card.)
pub fn intel_gpu_present() -> bool {
    std::fs::read_dir("/sys/class/drm").map(|rd| rd.flatten().any(|e| std::fs::read_to_string(e.path().join("device/vendor")).map(|v| v.trim() == "0x8086").unwrap_or(false))).unwrap_or(false)
}

/// Run `vainfo` (at most six seconds) and read what it says. No `vainfo`, an error or a timeout means "no hardware decode known".
pub fn probe() -> Caps {
    let intel = intel_gpu_present();
    let Ok(mut child) = Command::new("vainfo").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return parse_vainfo("", intel) };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(6) => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return parse_vainfo("", intel);
            }
        }
    }
    let mut text = String::new();
    if let Some(mut out) = child.stdout.take() {
        use std::io::Read;
        let _ = out.read_to_string(&mut text);
    }
    parse_vainfo(&text, intel)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test box's real `vainfo` output (shortened: the profile list is what matters).
    const IHD: &str = "vainfo: VA-API version: 1.23 (libva 2.23.0)\nvainfo: Driver version: Intel iHD driver for Intel(R) Gen Graphics - 26.1.5 ()\nvainfo: Supported profile and entrypoints\n      VAProfileNone                   :\tVAEntrypointVideoProc\n      VAProfileMPEG2Main              :\tVAEntrypointVLD\n      VAProfileH264Main               :\tVAEntrypointVLD\n      VAProfileH264Main               :\tVAEntrypointEncSlice\n      VAProfileH264High               :\tVAEntrypointVLD\n      VAProfileVP8Version0_3          :\tVAEntrypointVLD\n      VAProfileHEVCMain               :\tVAEntrypointVLD\n      VAProfileHEVCMain               :\tVAEntrypointEncSlice\n";

    #[test]
    fn the_real_intel_output_means_h264_and_hevc_in_hardware_and_no_av1() {
        let c = parse_vainfo(IHD, true);
        assert_eq!((c.h264_hw, c.hevc_hw, c.av1_hw, c.media_driver, c.intel_gpu), (true, true, false, true, true));
        assert_eq!(leanback::decode::max_height(&c), 2160);
    }

    #[test]
    fn encode_only_or_nothing_is_not_hardware_decode_and_failures_give_software_only() {
        let enc_only = "VAProfileH264Main : VAEntrypointEncSlice\nVAProfileHEVCMain : VAEntrypointEncSlice\n";
        let c = parse_vainfo(enc_only, true);
        assert_eq!((c.h264_hw, c.hevc_hw), (false, false), "encode is not decode");
        for junk in ["", "error: can't connect to X server!", "libva error: vaGetDriverNames() failed"] {
            let c = parse_vainfo(junk, true);
            assert_eq!((c.h264_hw, c.hevc_hw, c.av1_hw, c.media_driver), (false, false, false, false), "{junk:?}");
            assert_eq!(leanback::decode::max_height(&c), 720, "software only: ask for 720p");
        }
        let av1 = parse_vainfo("VAProfileAV1Profile0 : VAEntrypointVLD\n", false);
        assert!(av1.av1_hw && !av1.intel_gpu);
    }

    #[test]
    fn probing_never_panics_or_hangs_here() {
        let t = Instant::now();
        let _ = probe();
        assert!(t.elapsed() < Duration::from_secs(8));
    }
}
