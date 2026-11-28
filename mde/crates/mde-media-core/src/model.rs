//! Types shared by every Neighbourhood media app (Music, Video).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    Jellyfin,
    Subsonic,
    YoutubeMusic,
    /// Generic UPnP/DLNA MediaServer (Video).
    Dlna,
}

impl BackendKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Jellyfin => "Jellyfin",
            Self::Subsonic => "Airsonic / Subsonic",
            Self::YoutubeMusic => "YouTube Music",
            Self::Dlna => "DLNA / UPnP",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::Jellyfin => "JF",
            Self::Subsonic => "SS",
            Self::YoutubeMusic => "YT",
            Self::Dlna => "DL",
        }
    }

    /// Default TCP port for a server of this kind.
    pub fn default_port(self) -> u16 {
        match self {
            Self::Jellyfin => 8096,
            Self::Subsonic => 4040,
            Self::YoutubeMusic => 443,
            Self::Dlna => 8200,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerTarget {
    pub id: String,
    pub name: String,
    pub kind: BackendKind,
    pub base_url: String,
    pub username: String,
    pub password: String,
    pub from_neighbourhood: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TranscodeMode {
    Direct,
    #[default]
    Auto,
    Transcode,
}

impl TranscodeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "Direct",
            Self::Auto => "Auto",
            Self::Transcode => "Transcode",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Direct => Self::Auto,
            Self::Auto => Self::Transcode,
            Self::Transcode => Self::Direct,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcode_mode_cycles() {
        let m = TranscodeMode::Direct;
        assert_eq!(m.next().next().next(), m);
    }

    #[test]
    fn backend_kind_serde_is_snake_case() {
        assert_eq!(serde_json::to_string(&BackendKind::YoutubeMusic).unwrap(), "\"youtube_music\"");
        assert_eq!(serde_json::to_string(&BackendKind::Dlna).unwrap(), "\"dlna\"");
    }
}
