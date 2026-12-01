use serde::{Deserialize, Serialize};

pub use mde_media_core::model::{BackendKind, ServerTarget, TranscodeMode};

/// Where a catalog item came from (unified library).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    #[default]
    Server,
    YoutubeMusic,
    Local,
    Merged,
}

impl SourceKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Server => "LIB",
            Self::YoutubeMusic => "YT",
            Self::Local => "LOC",
            Self::Merged => "MIX",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub album_count: Option<u32>,
}

/// A music genre. `id` is what `genre_albums` takes (Jellyfin item id, Subsonic genre name).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Genre {
    pub id: String,
    pub name: String,
    pub album_count: Option<u32>,
    pub song_count: Option<u32>,
    /// A picture for the genre, when the server has one (Jellyfin keeps images on genre items that have them).
    #[serde(default)]
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub year: Option<i32>,
    pub cover_url: Option<String>,
    pub track_count: Option<u32>,
    #[serde(default)]
    pub source: SourceKind,
    /// Alternate source ids when hard-merged (e.g. YTM fills gaps).
    #[serde(default)]
    pub alt_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub album: String,
    pub album_id: Option<String>,
    pub duration_secs: Option<u64>,
    pub track_num: Option<u32>,
    pub cover_url: Option<String>,
    pub stream_url: String,
    pub content_type: Option<String>,
    pub bit_rate: Option<u32>,
    /// Sample rate Hz when known (audiophile column).
    #[serde(default)]
    pub sample_rate: Option<u32>,
    /// Container / codec label (flac, opus, m4a, …).
    #[serde(default)]
    pub format: Option<String>,
    pub liked: bool,
    #[serde(default)]
    pub source: SourceKind,
    #[serde(default)]
    pub video_url: Option<String>,
    /// The composer when the server reports one (OpenSubsonic `displayComposer` / `contributors`, a `composer` field).
    #[serde(default)]
    pub composer: Option<String>,
    /// Release year and genre when the server reports them (the credits card, W1014).
    #[serde(default)]
    pub year: Option<u32>,
    #[serde(default)]
    pub genre: Option<String>,
}

/// A separate video the Watch tab can show. Audio playback does not require one.
pub fn watchable_video(url: Option<&str>) -> bool {
    url.is_some_and(|url| {
        let url = url.trim();
        url.starts_with("https://") || url.starts_with("http://") || url.starts_with("file:")
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub song_count: Option<u32>,
    pub cover_url: Option<String>,
    pub owner: Option<String>,
    pub revision: Option<String>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Podcast {
    pub id: String,
    pub title: String,
    pub description: String,
    pub cover_url: Option<String>,
    pub episode_count: Option<u32>,
    /// Original feed URL when the server knows it. Used to subscribe and refresh.
    #[serde(default)]
    pub feed_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PodcastEpisode {
    pub id: String,
    pub title: String,
    pub podcast_id: String,
    pub duration_secs: Option<u64>,
    pub stream_url: String,
    pub cover_url: Option<String>,
    pub published: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RadioStation {
    pub id: String,
    pub name: String,
    pub stream_url: String,
    pub homepage: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
    pub playlists: Vec<Playlist>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HomeShelf {
    pub id: String,
    pub title: String,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
    pub playlists: Vec<Playlist>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Repeat off",
            Self::All => "Repeat all",
            Self::One => "Repeat one",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_needs_a_real_video_url_and_transcode_cycles_and_repeat_cycles() {
        // Merged from `watch_needs_a_real_video_url_and_transcode_cycles` and `repeat_cycles`; each runs in its own closure.
        (|| {
        // Merged from `watch_needs_a_real_video_url` and `transcode_cycles`; each runs in its own closure.
        (|| {
        assert!(!watchable_video(None));
        assert!(!watchable_video(Some("")));
        assert!(!watchable_video(Some("not a url")));
        assert!(watchable_video(Some("https://example/video")));
    })();
        (|| {
        assert_eq!(TranscodeMode::Direct.next(), TranscodeMode::Auto);
        assert_eq!(TranscodeMode::Auto.next(), TranscodeMode::Transcode);
        assert_eq!(TranscodeMode::Transcode.next(), TranscodeMode::Direct);
    })();
    })();
        (|| {
        assert_eq!(RepeatMode::Off.next(), RepeatMode::All);
        assert_eq!(RepeatMode::One.next(), RepeatMode::Off);
    })();
    }
}
