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
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self { font: "Sans".into(), size_pct: 100, color: "#ffffff".into(), outline: true, background_opacity: 0, position_pct: 0 }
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
    pub night_mode: bool,
    pub reduced_motion: bool,
    pub tv_mode: bool,
    pub download_cap_gb: u32,
    pub download_dir: Option<PathBuf>,
    pub control_port: u16,
    pub last_server: Option<String>,
    /// Show Pluto TV channels in the Live tab (contacts pluto.tv only when that tab is opened).
    pub pluto_enabled: bool,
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
            night_mode: false,
            reduced_motion: false,
            tv_mode: false,
            download_cap_gb: 50,
            download_dir: None,
            control_port: 3848,
            last_server: None,
            pluto_enabled: true,
            tuning_nudge: true,
            youtube_enabled: true,
            youtube_cap: 0,
            sponsorblock: true,
            youtube_preload: true,
        }
    }
}

impl Settings {
    pub fn max_bitrate(&self) -> u64 {
        QUALITY_PRESETS.get(self.quality).map(|p| p.1).unwrap_or(0)
    }

    pub fn download_path(&self) -> PathBuf {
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
    fn round_trips_and_defaults_on_missing_or_corrupt() {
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
    }

    #[test]
    fn old_files_missing_new_fields_keep_what_they_have() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s.json");
        std::fs::write(&p, r#"{"night_mode": true, "quality": 2}"#).unwrap();
        let s = Settings::load_from(&p);
        assert!(s.night_mode && s.quality == 2);
        assert!(s.autoplay_next, "missing field falls back to its default");
        assert_eq!(s.control_port, 3848);
    }

    #[test]
    fn quality_presets_map_to_bitrate_and_clamp() {
        let mut s = Settings::default();
        assert_eq!(s.max_bitrate(), 0);
        s.quality = 4;
        assert_eq!(s.max_bitrate(), 4_000_000);
        s.quality = 999;
        assert_eq!(s.max_bitrate(), 0, "out-of-range index is 'Original', not a panic");
    }
}
