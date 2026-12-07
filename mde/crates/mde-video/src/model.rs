//! Backend-neutral video model.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Movie,
    Series,
    Season,
    Episode,
    MusicVideo,
    /// Home video / generic video file.
    Video,
    Channel,
    Program,
    Recording,
    YouTube,
    Collection,
    Person,
    #[default]
    Unknown,
}

impl ItemKind {
    /// Jellyfin `BaseItemKind` name.
    pub fn from_jellyfin(s: &str) -> Self {
        match s {
            "Movie" => Self::Movie,
            "Series" => Self::Series,
            "Season" => Self::Season,
            "Episode" => Self::Episode,
            "MusicVideo" => Self::MusicVideo,
            "Video" => Self::Video,
            "TvChannel" | "LiveTvChannel" => Self::Channel,
            "Program" | "LiveTvProgram" => Self::Program,
            "Recording" => Self::Recording,
            "BoxSet" | "Folder" | "CollectionFolder" => Self::Collection,
            "Person" => Self::Person,
            _ => Self::Unknown,
        }
    }

    /// Poster (2:3) vs thumbnail (16:9) presentation.
    pub fn is_landscape(self) -> bool {
        matches!(self, Self::Episode | Self::Program | Self::Channel | Self::MusicVideo | Self::YouTube | Self::Video)
    }

    pub fn is_playable(self) -> bool {
        matches!(
            self,
            Self::Movie | Self::Episode | Self::MusicVideo | Self::Video | Self::Recording | Self::YouTube | Self::Channel | Self::Program
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaSummary {
    pub container: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub channels: Option<u32>,
    pub bitrate: Option<u64>,
    /// The disc the file came from when the server says so ("dvd" / "bluray": Jellyfin's VideoType / IsoType).
    #[serde(default)]
    pub disc: Option<String>,
    /// HDR flavour from the video stream ("hdr10", "dolbyvision", "hlg"), when reported.
    #[serde(default)]
    pub hdr: Option<String>,
    /// The file's name, used only to read words like BluRay or DTS-HD from release names.
    #[serde(default)]
    pub file_name: Option<String>,
}

impl MediaSummary {
    /// The format badges for this item (the shared look, see `::leanback::brand`): the disc it came from, picture (4K/1080p,
    /// HDR), video codec, sound, container. Only what the server reports (and what its file name plainly says) is shown.
    pub fn brands(&self) -> Vec<leanback::brand::Brand> {
        use leanback::brand::{brand_for, brands_in, Brand};
        let mut out: Vec<Brand> = Vec::new();
        let mut add = |b: Option<Brand>| {
            if let Some(b) = b {
                if !out.contains(&b) {
                    out.push(b);
                }
            }
        };
        let name_brands = self.file_name.as_deref().map(brands_in).unwrap_or_default();
        // Disc: the server's own word first; otherwise the file name's.
        add(self.disc.as_deref().and_then(brand_for));
        if self.disc.is_none() {
            for b in &name_brands {
                if b.family == leanback::brand::Family::Disc {
                    add(Some(*b));
                }
            }
        }
        add(self.resolution_label().and_then(brand_for));
        add(self.hdr.as_deref().and_then(brand_for));
        add(self.video_codec.as_deref().and_then(brand_for));
        add(self.audio_codec.as_deref().and_then(brand_for));
        // Cinema sound the codec name alone does not give (Atmos, DTS-HD) from the file name.
        for b in &name_brands {
            if b.family == leanback::brand::Family::Surround && matches!(b.label, "Dolby Atmos" | "DTS-HD" | "DTS:X") {
                add(Some(*b));
            }
        }
        add(self.container.as_deref().and_then(brand_for));
        out
    }

    /// "4K", "1080p", "720p", "SD".
    pub fn resolution_label(&self) -> Option<&'static str> {
        let h = self.height?;
        let w = self.width.unwrap_or(0);
        Some(if w >= 3000 || h >= 2000 {
            "4K"
        } else if w >= 1800 || h >= 1000 {
            "1080p"
        } else if w >= 1200 || h >= 700 {
            "720p"
        } else {
            "SD"
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub role: String,
    /// "Actor", "Director", "Writer", ...
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    /// Which connected backend owns this item.
    pub backend_id: String,
    pub kind: ItemKind,
    pub title: String,
    pub year: Option<i32>,
    pub overview: String,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    /// Official rating, e.g. "PG-13".
    pub rating: Option<String>,
    pub community_rating: Option<f32>,
    pub runtime_secs: Option<u64>,
    pub series_id: Option<String>,
    pub series_name: Option<String>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    /// Resume point.
    pub resume_secs: u64,
    pub played: bool,
    pub favourite: bool,
    pub provider_ids: BTreeMap<String, String>,
    pub has_primary: bool,
    pub backdrop_count: u32,
    pub has_logo: bool,
    pub primary_blurhash: Option<String>,
    pub media: MediaSummary,
    pub people: Vec<Person>,
    /// Added to the library (unix seconds), 0 = unknown.
    pub added: i64,
    pub child_count: Option<u32>,
    /// Episodes not yet watched (a show's `UnplayedItemCount`).
    #[serde(default)]
    pub unplayed: Option<u32>,
    /// A live stream (YouTube Live): plays in live mode.
    pub live: bool,
    /// Scrubbing preview sheets the server generated for this video, if any.
    #[serde(default)]
    pub trickplay: Option<Trickplay>,
}

/// One resolution of a video's trickplay thumbnails: sheets of `tile_w × tile_h` frames, one every
/// `interval_ms`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trickplay {
    pub source_id: String,
    /// Width (the server's key) and size of one frame.
    pub width: u32,
    pub height: u32,
    pub tile_w: u32,
    pub tile_h: u32,
    pub count: u32,
    pub interval_ms: u32,
}

impl Item {
    /// 0.0–1.0 watched fraction from the resume point, if meaningful.
    pub fn progress(&self) -> Option<f32> {
        let total = self.runtime_secs? as f32;
        if total <= 0.0 || self.resume_secs == 0 {
            return None;
        }
        Some((self.resume_secs as f32 / total).clamp(0.0, 1.0))
    }

    /// "S1E2" for episodes.
    pub fn episode_label(&self) -> Option<String> {
        Some(format!("S{}E{}", self.season_number?, self.episode_number?))
    }

    /// Title for list rows: "Show — S1E2 · Title" for episodes.
    pub fn display_title(&self) -> String {
        match (self.kind, &self.series_name, self.episode_label()) {
            (ItemKind::Episode, Some(show), Some(label)) => format!("{show} — {label} · {}", self.title),
            _ => self.title.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub id: String,
    pub name: String,
    /// Jellyfin `CollectionType`: movies, tvshows, homevideos, musicvideos, livetv, music, ...
    pub collection_type: String,
}

impl Library {
    pub fn is_video(&self) -> bool {
        matches!(self.collection_type.as_str(), "movies" | "tvshows" | "homevideos" | "musicvideos" | "boxsets" | "livetv" | "")
    }
}

#[derive(Debug, Clone, Default)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ItemQuery {
    pub parent_id: Option<String>,
    pub kinds: Vec<ItemKind>,
    pub sort_by: Option<String>,
    pub descending: bool,
    pub start: u64,
    pub limit: u64,
    pub search: Option<String>,
    pub genres: Vec<String>,
    pub years: Vec<i32>,
    pub min_community_rating: Option<f32>,
    pub unplayed_only: bool,
    pub played_only: bool,
    /// Started but not finished.
    pub resumable: bool,
    pub favourites_only: bool,
    pub person_id: Option<String>,
    pub studio_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayMethod {
    DirectPlay,
    DirectStream,
    Transcode,
}

impl PlayMethod {
    pub fn jellyfin_name(self) -> &'static str {
        match self {
            Self::DirectPlay => "DirectPlay",
            Self::DirectStream => "DirectStream",
            Self::Transcode => "Transcode",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioTrack {
    /// Jellyfin stream index.
    pub index: i32,
    pub language: Option<String>,
    pub title: String,
    pub codec: String,
    pub channels: Option<u32>,
    pub default: bool,
    /// Flagged as audio description / visually impaired.
    pub description: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SubTrack {
    pub index: i32,
    pub language: Option<String>,
    pub title: String,
    pub codec: String,
    pub default: bool,
    pub forced: bool,
    /// Text (srt/ass/vtt) vs image (pgs/vobsub).
    pub is_text: bool,
    /// Absolute URL when the server delivers it as a sidecar.
    pub external_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackPlan {
    pub item_id: String,
    pub media_source_id: String,
    pub method: PlayMethod,
    pub url: String,
    /// Separate audio stream (YouTube serves video and audio apart). `None` for muxed sources.
    #[serde(default)]
    pub audio_url: Option<String>,
    pub container: Option<String>,
    pub play_session_id: String,
    pub audio: Vec<AudioTrack>,
    pub subtitles: Vec<SubTrack>,
    pub runtime_secs: Option<u64>,
    /// Why the server chose to transcode (empty for direct play).
    pub transcode_reasons: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SegmentKind {
    Intro,
    Outro,
    Recap,
    Preview,
    Commercial,
    /// SponsorBlock categories (YouTube).
    Sponsor,
    SelfPromo,
    Interaction,
    OffTopic,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub kind: SegmentKind,
    pub start_secs: f64,
    pub end_secs: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_and_labels_and_resolution_buckets() {
        // Merged from `progress_and_labels` and `resolution_buckets`; each runs in its own closure.
        (|| {
        let mut it = Item { runtime_secs: Some(200), resume_secs: 50, ..Default::default() };
        assert_eq!(it.progress(), Some(0.25));
        it.resume_secs = 0;
        assert_eq!(it.progress(), None);
        it.resume_secs = 999;
        assert_eq!(it.progress(), Some(1.0), "clamped");
        let ep = Item {
            kind: ItemKind::Episode,
            title: "Pilot".into(),
            series_name: Some("Show".into()),
            season_number: Some(1),
            episode_number: Some(2),
            ..Default::default()
        };
        assert_eq!(ep.display_title(), "Show — S1E2 · Pilot");
    })();
        (|| {
        let m = |w, h| MediaSummary { width: Some(w), height: Some(h), ..Default::default() };
        assert_eq!(m(3840, 2160).resolution_label(), Some("4K"));
        assert_eq!(m(1920, 1080).resolution_label(), Some("1080p"));
        assert_eq!(m(1920, 800).resolution_label(), Some("1080p"), "scope-ratio film");
        assert_eq!(m(1280, 720).resolution_label(), Some("720p"));
        assert_eq!(m(720, 480).resolution_label(), Some("SD"));
        assert_eq!(MediaSummary::default().resolution_label(), None);
    })();
    }

    #[test]
    fn kinds() {
        assert_eq!(ItemKind::from_jellyfin("Movie"), ItemKind::Movie);
        assert_eq!(ItemKind::from_jellyfin("BoxSet"), ItemKind::Collection);
        assert_eq!(ItemKind::from_jellyfin("Wat"), ItemKind::Unknown);
        assert!(ItemKind::Episode.is_landscape() && !ItemKind::Movie.is_landscape());
        assert!(!ItemKind::Series.is_playable());
    }

    #[test]
    fn a_movie_gets_its_disc_picture_codec_sound_and_container_badges_from_what_is_reported() {
        let m = MediaSummary { container: Some("mkv".into()), width: Some(3840), height: Some(2160), video_codec: Some("hevc".into()), audio_codec: Some("truehd".into()), channels: Some(8), disc: Some("bluray".into()), hdr: Some("dolbyvision".into()), file_name: Some("Movie.2160p.UHD.BluRay.TrueHD.Atmos.mkv".into()), ..Default::default() };
        let l: Vec<&str> = m.brands().iter().map(|b| b.label).collect();
        assert_eq!(l, ["Blu-ray", "4K", "Dolby Vision", "H.265", "Dolby TrueHD", "Dolby Atmos", "MKV"]);
        // A DVD-sized rip with nothing but a codec: only what is known.
        let sd = MediaSummary { width: Some(720), height: Some(480), video_codec: Some("mpeg2video".into()), audio_codec: Some("ac3".into()), disc: Some("dvd".into()), ..Default::default() };
        assert_eq!(sd.brands().iter().map(|b| b.label).collect::<Vec<_>>(), ["DVD", "SD", "MPEG-2", "Dolby Digital"]);
        assert!(MediaSummary::default().brands().is_empty(), "nothing reported, no badges");
        // The file name is only a hint for the disc when the server says nothing.
        let by_name = MediaSummary { file_name: Some("Film 1080p BluRay x264.mkv".into()), ..Default::default() };
        assert_eq!(by_name.brands().iter().map(|b| b.label).collect::<Vec<_>>(), ["Blu-ray"]);
    }
}
