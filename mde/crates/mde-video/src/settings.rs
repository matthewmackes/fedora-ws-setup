//! W704: user settings, stored as JSON in `~/.config/neighbourhood-video/settings.json`.

use anyhow::Result;
use mde_media_core::model::TranscodeMode;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleMode {
    Off,
    /// Only forced tracks in the audio language.
    #[default]
    Forced,
    Always,
}

/// Quality presets: (label, bits/s, max height). 0 = unlimited.
pub const QUALITY_PRESETS: &[(&str, u64, u32)] = &[
    ("Original", 0, 0),
    ("4K · 40 Mbps", 40_000_000, 2160),
    ("1080p · 20 Mbps", 20_000_000, 1080),
    ("1080p · 10 Mbps", 10_000_000, 1080),
    ("720p · 4 Mbps", 4_000_000, 720),
    ("480p · 1.5 Mbps", 1_500_000, 480),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SubtitleStyle {
    pub font: String,
    /// Percent of the default size.
    pub size_pct: u32,
    pub color: String,
    pub outline: bool,
    pub background_opacity: u32,
    /// 0 = bottom, 100 = top.
    pub position_pct: u32,
    /// Shift subtitles later (+) or earlier (−), in milliseconds.
    pub delay_ms: i32,
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self { font: "Sans".into(), size_pct: 100, color: "#ffffff".into(), outline: true, background_opacity: 0, position_pct: 0, delay_ms: 0 }
    }
}

/// How multichannel (5.1 / 7.1) sound is folded down to two speakers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Downmix {
    /// Leave channels alone; the sound server mixes if the output is stereo.
    #[default]
    Off,
    /// ITU-R BS.775: centre and rears at −3 dB.
    Standard,
    /// Louder centre, quieter rears: easier to follow speech on headphones.
    DialogueForward,
}

impl Downmix {
    pub const ALL: [(Downmix, &'static str); 3] = [(Downmix::Off, "Off (let the system mix)"), (Downmix::Standard, "Standard (ITU)"), (Downmix::DialogueForward, "Dialogue forward")];

    /// Rows are the output channels [L, R]; columns follow GStreamer's order for the source:
    /// 5.1 = FL FR FC LFE RL RR, 7.1 = FL FR FC LFE RL RR SL SR. Rows are scaled so full-scale input
    /// in every channel cannot exceed full scale. `None` for layouts that need no folding.
    pub fn matrix(self, channels: u32) -> Option<Vec<Vec<f64>>> {
        if self == Downmix::Off || !(channels == 6 || channels == 8) {
            return None;
        }
        let (front, centre, rear) = match self {
            Downmix::Standard => (1.0, 0.7071, 0.7071),
            _ => (0.8, 1.0, 0.5),
        };
        let norm = front + centre + rear * if channels == 8 { 2.0 } else { 1.0 };
        let row = |left: bool| {
            let mut r = vec![0.0; channels as usize];
            r[if left { 0 } else { 1 }] = front / norm;
            r[2] = centre / norm;
            // LFE (index 3) is dropped: it is for the subwoofer and muddies headphones.
            r[if left { 4 } else { 5 }] = rear / norm;
            if channels == 8 {
                r[if left { 6 } else { 7 }] = rear / norm;
            }
            r
        };
        Some(vec![row(true), row(false)])
    }
}

/// Size presets: label and percent of the default.
pub const SIZE_PRESETS: &[(&str, u32)] = &[("Small", 75), ("Medium", 100), ("Large", 140), ("Extra large", 190)];
/// Delay is clamped so a slip of the finger cannot push captions out of the film.
pub const MAX_DELAY_MS: i32 = 30_000;

impl SubtitleStyle {
    /// Pango font description for the overlay, e.g. "Sans Bold 31". Size is 22 pt at 100 %, never below 8.
    pub fn font_desc(&self) -> String {
        let font = if self.font.trim().is_empty() { "Sans" } else { self.font.trim() };
        format!("{} {}", font, (22 * self.size_pct.clamp(25, 400) / 100).max(8))
    }

    /// The delay in nanoseconds as the GStreamer offset properties expect (always within ±30 s).
    pub fn delay_ns(&self) -> i64 {
        self.delay_ms.clamp(-MAX_DELAY_MS, MAX_DELAY_MS) as i64 * 1_000_000
    }

    /// Move the delay by `step_ms`, staying within the limit.
    pub fn nudge_delay(&mut self, step_ms: i32) {
        self.delay_ms = (self.delay_ms + step_ms).clamp(-MAX_DELAY_MS, MAX_DELAY_MS);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub mode: TranscodeMode,
    pub quality: usize,
    pub autoplay_next: bool,
    pub auto_skip_intro: bool,
    pub subtitle_mode: SubtitleMode,
    pub subtitle_lang: String,
    pub audio_lang: String,
    pub prefer_audio_description: bool,
    pub subtitle_style: SubtitleStyle,
    pub downmix: Downmix,
    pub night_mode: bool,
    pub reduced_motion: bool,
    /// Superseded by Lean Back (W744/W837): migrated to `leanback_last` at start.
    pub tv_mode: bool,
    /// The window was in Lean Back when the app last ran (W837).
    pub leanback_last: bool,
    /// The guide plays the focused channel muted in a corner after focus rests on it (W853).
    pub lean_preview: bool,
    /// Playbacks in Lean Back that have shown the key-hint toast (it stops after a few).
    pub leanback_hints_seen: u32,
    /// Manual quality choice in Lean Back (index into `QUALITY_PRESETS`); None = automatic (W867).
    pub leanback_quality: Option<usize>,
    pub download_cap_gb: u32,
    pub download_dir: Option<PathBuf>,
    pub control_port: u16,
    pub last_server: Option<String>,
    /// Show Pluto TV channels in the Live tab (contacts pluto.tv only when that tab is opened).
    pub pluto_enabled: bool,
    /// Live recording buffer for Pluto: seconds behind live that playback runs (0 = off, play the channel directly).
    pub pluto_buffer_secs: u32,
    /// The network bar at the top of the player (source, buffer, Wi-Fi, round-trip time).
    pub show_net_bar: bool,
    /// Offer server improvements at the moment they would help (e.g. tone-mapping on first HDR playback).
    pub tuning_nudge: bool,
    /// Show the YouTube tab (it contacts YouTube only when opened or searched).
    pub youtube_enabled: bool,
    /// Tallest YouTube stream to ask for (0 = whatever this machine decodes in hardware).
    pub youtube_cap: u32,
    /// Skip sponsor segments on YouTube (and offer Skip for intros etc.), via SponsorBlock.
    pub sponsorblock: bool,
    /// Refresh the subscriptions feed in the background at startup (public RSS only; no cookies).
    pub youtube_preload: bool,
    /// When a video starts, pause Neighbourhood Music if it is playing.
    pub pause_other_app: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: TranscodeMode::Auto,
            quality: 0,
            autoplay_next: true,
            auto_skip_intro: false,
            subtitle_mode: SubtitleMode::Forced,
            subtitle_lang: "eng".into(),
            audio_lang: "eng".into(),
            prefer_audio_description: false,
            subtitle_style: SubtitleStyle::default(),
            downmix: Downmix::Off,
            night_mode: false,
            reduced_motion: false,
            tv_mode: false,
            leanback_last: false,
            lean_preview: true,
            leanback_hints_seen: 0,
            leanback_quality: None,
            download_cap_gb: 50,
            download_dir: None,
            control_port: 3848,
            last_server: None,
            pluto_enabled: true,
            pluto_buffer_secs: 20,
            show_net_bar: true,
            tuning_nudge: true,
            youtube_enabled: true,
            youtube_cap: 0,
            sponsorblock: true,
            youtube_preload: true,
            pause_other_app: true,
        }
    }
}

impl Settings {
    pub fn max_bitrate(&self) -> u64 {
        QUALITY_PRESETS.get(self.quality).map(|p| p.1).unwrap_or(0)
    }

    pub fn download_path(&self) -> PathBuf {
        // Debug builds only: point the app at a scratch folder for testing.
        #[cfg(debug_assertions)]
        if let Ok(d) = std::env::var("NV_DEV_DL_DIR") {
            return PathBuf::from(d);
        }
        self.download_dir.clone().unwrap_or_else(|| dirs::video_dir().unwrap_or_else(|| PathBuf::from(".")).join("Neighbourhood"))
    }

    pub fn path() -> PathBuf {
        dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("settings.json")
    }

    /// Missing or corrupt file means defaults; one bad field never loses the rest (`#[serde(default)]`).
    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    /// Atomic write (temp file + rename) so a crash cannot leave half a file.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_matrices_fold_5_1_and_7_1_without_clipping_and_subtitle_style_maps_to_pango_and_offsets() {
        // Merged from `downmix_matrices_fold_5_1_and_7_1_without_clipping` and `subtitle_style_maps_to_pango_and_offsets`; each runs in its own closure.
        (|| {
        assert!(Downmix::Off.matrix(6).is_none() && Downmix::Standard.matrix(2).is_none() && Downmix::Standard.matrix(1).is_none());
        for mode in [Downmix::Standard, Downmix::DialogueForward] {
            for ch in [6u32, 8] {
                let m = mode.matrix(ch).unwrap();
                assert_eq!((m.len(), m[0].len()), (2, ch as usize));
                for row in &m {
                    assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-9, "{mode:?} {ch}: every row sums to 1 so nothing clips");
                    assert_eq!(row[3], 0.0, "LFE is dropped");
                }
                assert!(m[0][1] == 0.0 && m[1][0] == 0.0, "left stays left, right stays right");
            }
        }
        let (std, dia) = (Downmix::Standard.matrix(6).unwrap(), Downmix::DialogueForward.matrix(6).unwrap());
        assert!(dia[0][2] / dia[0][4] > std[0][2] / std[0][4], "dialogue mode favours the centre over the rears");
    })();
        (|| {
        let mut st = SubtitleStyle::default();
        assert_eq!(st.font_desc(), "Sans 22");
        st.size_pct = 190;
        st.font = "  Noto Sans Bold ".into();
        assert_eq!(st.font_desc(), "Noto Sans Bold 41");
        st.size_pct = 1;
        st.font = "".into();
        assert_eq!(st.font_desc(), "Sans 8", "tiny sizes are floored, empty font falls back");
        assert_eq!(SubtitleStyle::default().delay_ns(), 0);
        st.nudge_delay(100);
        st.nudge_delay(100);
        assert_eq!(st.delay_ns(), 200_000_000);
        st.nudge_delay(-500);
        assert_eq!(st.delay_ns(), -300_000_000, "earlier is negative");
        st.nudge_delay(10_000_000);
        assert_eq!(st.delay_ms, MAX_DELAY_MS, "clamped");
        assert!(SIZE_PRESETS.iter().any(|p| p.1 == 100));
        let back: SubtitleStyle = serde_json::from_str("{\"font\":\"Mono\"}").unwrap();
        assert_eq!(back.delay_ms, 0, "old settings files still load");
    })();
    }

    #[test]
    fn round_trips_and_defaults_on_missing_or_corrupt_and_the_new_network_settings_round_trip_and_old_files_() {
        // Merged from `round_trips_and_defaults_on_missing_or_corrupt` and `the_new_network_settings_round_trip_and_old_files_get_sensible_defaults`; each runs in its own closure.
        (|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s.json");
        assert_eq!(Settings::load_from(&p), Settings::default());
        let mut s = Settings::default();
        s.quality = 4;
        s.night_mode = true;
        s.subtitle_style.size_pct = 140;
        s.save_to(&p).unwrap();
        assert_eq!(Settings::load_from(&p), s);
        std::fs::write(&p, "{ not json").unwrap();
        assert_eq!(Settings::load_from(&p), Settings::default());
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s.json");
        std::fs::write(&p, r#"{"quality": 2}"#).unwrap();
        let old = Settings::load_from(&p);
        assert_eq!((old.pluto_buffer_secs, old.show_net_bar), (20, true), "an old file gets the recommended buffer and the bar on");
        let mut s = Settings::default();
        s.pluto_buffer_secs = 0;
        s.show_net_bar = false;
        s.save_to(&p).unwrap();
        let back = Settings::load_from(&p);
        assert_eq!((back.pluto_buffer_secs, back.show_net_bar), (0, false));
    })();
    }

    #[test]
    fn old_files_missing_new_fields_keep_what_they_have_and_quality_presets_map_to_bitrate_and_clamp() {
        // Merged from `old_files_missing_new_fields_keep_what_they_have` and `quality_presets_map_to_bitrate_and_clamp`; each runs in its own closure.
        (|| {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s.json");
        std::fs::write(&p, r#"{"night_mode": true, "quality": 2}"#).unwrap();
        let s = Settings::load_from(&p);
        assert!(s.night_mode && s.quality == 2);
        assert!(s.autoplay_next, "missing field falls back to its default");
        assert_eq!(s.control_port, 3848);
    })();
        (|| {
        let mut s = Settings::default();
        assert_eq!(s.max_bitrate(), 0);
        s.quality = 4;
        assert_eq!(s.max_bitrate(), 4_000_000);
        s.quality = 999;
        assert_eq!(s.max_bitrate(), 0, "out-of-range index is 'Original', not a panic");
    })();
    }
}
