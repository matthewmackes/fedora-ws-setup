//! MPRIS2 player interface for media keys / AVRCP / shell now-playing,
//! generic over the app's player via [`MprisPlayer`].

use anyhow::Result;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use zbus::{connection::Builder, interface, object_server::SignalEmitter, Connection};

/// `xesam:` / `mpris:` metadata for the current item.
#[derive(Debug, Clone, Default)]
pub struct MprisMeta {
    /// D-Bus object path, e.g. `/org/mde/NeighbourhoodMusic/<id>`.
    pub track_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub length_us: Option<i64>,
    pub art_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopStatus {
    None,
    Track,
    Playlist,
}

impl LoopStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Track => "Track",
            Self::Playlist => "Playlist",
        }
    }
}

/// What MPRIS needs from an app's player.
pub trait MprisPlayer: Send + Sync + 'static {
    /// Well-known name suffix: `org.mpris.MediaPlayer2.<bus_suffix>` (e.g. `NeighbourhoodMusic`).
    fn bus_suffix(&self) -> &str;
    fn identity(&self) -> &str;
    fn desktop_entry(&self) -> &str;
    fn mime_types(&self) -> Vec<String>;

    fn play(&self);
    fn pause(&self);
    fn toggle(&self);
    fn stop(&self);
    fn next(&self);
    fn previous(&self);
    /// Absolute seek, in whole seconds.
    fn seek_to_secs(&self, secs: u64);
    fn position_us(&self) -> i64;
    fn open_uri(&self, uri: &str);
    fn raise(&self);
    fn quit(&self);

    fn is_playing(&self) -> bool;
    fn has_current(&self) -> bool;
    fn metadata(&self) -> Option<MprisMeta>;
    fn volume(&self) -> f64;
    fn set_volume(&self, volume: f64);
    fn shuffle(&self) -> bool {
        false
    }
    fn loop_status(&self) -> LoopStatus {
        LoopStatus::None
    }
    fn can_go_next(&self) -> bool {
        true
    }
    fn can_go_previous(&self) -> bool {
        true
    }
}

enum Notice {
    Seeked(i64),
    Changed,
}

fn notice_slot() -> &'static Mutex<Vec<Notice>> {
    static SLOT: OnceLock<Mutex<Vec<Notice>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(Vec::new()))
}

/// Position in microseconds. Desktop shells use the Seeked signal, not a Position property change.
pub fn note_seek_us(position_us: i64) {
    notice_slot().lock().push(Notice::Seeked(position_us.max(0)));
}

/// PlaybackStatus and Metadata changed (track, play, pause, stop).
pub fn note_changed() {
    notice_slot().lock().push(Notice::Changed);
}

fn drain_notices() -> Vec<Notice> {
    std::mem::take(&mut *notice_slot().lock())
}

pub struct MprisHub {
    conn: Connection,
}

struct Root {
    player: Arc<dyn MprisPlayer>,
}

struct PlayerIface {
    player: Arc<dyn MprisPlayer>,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> String {
        self.player.identity().to_string()
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        self.player.desktop_entry().to_string()
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["http".into(), "https".into()]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        self.player.mime_types()
    }
    fn raise(&self) {
        self.player.raise();
    }
    fn quit(&self) {
        self.player.quit();
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl PlayerIface {
    fn next(&self) {
        self.player.next();
    }
    fn previous(&self) {
        self.player.previous();
    }
    fn pause(&self) {
        self.player.pause();
    }
    fn play_pause(&self) {
        self.player.toggle();
    }
    fn stop(&self) {
        self.player.stop();
    }
    fn play(&self) {
        self.player.play();
    }
    fn seek(&self, offset: i64) {
        let pos = self.player.position_us() / 1_000_000 + offset / 1_000_000;
        self.player.seek_to_secs(pos.max(0) as u64);
    }
    fn set_position(&self, _track_id: zvariant::ObjectPath<'_>, position: i64) {
        self.player.seek_to_secs((position / 1_000_000).max(0) as u64);
    }
    fn open_uri(&self, uri: &str) {
        self.player.open_uri(uri);
    }

    #[zbus(property)]
    fn playback_status(&self) -> String {
        if self.player.is_playing() {
            "Playing".into()
        } else if self.player.has_current() {
            "Paused".into()
        } else {
            "Stopped".into()
        }
    }

    #[zbus(property)]
    fn loop_status(&self) -> String {
        self.player.loop_status().as_str().into()
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.player.shuffle()
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, zvariant::Value<'_>> {
        metadata_map(self.player.metadata().as_ref())
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.player.volume()
    }

    #[zbus(property)]
    fn set_volume(&self, vol: f64) {
        self.player.set_volume(vol);
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        self.player.position_us()
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.player.can_go_next()
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.player.can_go_previous()
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;
}

/// Build the MPRIS metadata dictionary (public for tests).
pub fn metadata_map(meta: Option<&MprisMeta>) -> HashMap<String, zvariant::Value<'static>> {
    let mut m = HashMap::new();
    let Some(t) = meta else {
        return m;
    };
    m.insert("mpris:trackid".into(), zvariant::Value::new(t.track_id.clone()));
    if let Some(d) = t.length_us {
        m.insert("mpris:length".into(), zvariant::Value::new(d));
    }
    if let Some(ref art) = t.art_url {
        m.insert("mpris:artUrl".into(), zvariant::Value::new(art.clone()));
    }
    m.insert("xesam:title".into(), zvariant::Value::new(t.title.clone()));
    m.insert("xesam:artist".into(), zvariant::Value::new(t.artists.clone()));
    if let Some(ref album) = t.album {
        m.insert("xesam:album".into(), zvariant::Value::new(album.clone()));
    }
    m
}

pub async fn start(player: Arc<dyn MprisPlayer>) -> Result<MprisHub> {
    let name = format!("org.mpris.MediaPlayer2.{}", player.bus_suffix());
    let root = Root { player: player.clone() };
    let iface = PlayerIface { player };
    let conn = Builder::session()?
        .name(name)?
        .serve_at("/org/mpris/MediaPlayer2", root)?
        .serve_at("/org/mpris/MediaPlayer2", iface)?
        .build()
        .await?;
    Ok(MprisHub { conn })
}

async fn publish(conn: &Connection) {
    let batch = drain_notices();
    if batch.is_empty() {
        return;
    }
    let Ok(iface_ref) = conn
        .object_server()
        .interface::<_, PlayerIface>("/org/mpris/MediaPlayer2")
        .await
    else {
        return;
    };
    let emitter = iface_ref.signal_emitter().clone();
    for notice in batch {
        match notice {
            Notice::Seeked(pos) => {
                if let Err(err) = PlayerIface::seeked(&emitter, pos).await {
                    tracing::debug!(%err, "mpris Seeked");
                }
            }
            Notice::Changed => {
                let iface = iface_ref.get().await;
                if let Err(err) = iface.playback_status_changed(&emitter).await {
                    tracing::debug!(%err, "mpris PlaybackStatus");
                }
                if let Err(err) = iface.metadata_changed(&emitter).await {
                    tracing::debug!(%err, "mpris Metadata");
                }
            }
        }
    }
}

/// Serve MPRIS on a background thread until the process exits.
pub fn spawn(player: Arc<dyn MprisPlayer>) {
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(rt) => rt,
            Err(err) => {
                tracing::warn!(%err, "mpris runtime");
                return;
            }
        };
        rt.block_on(async move {
            let hub = match start(player).await {
                Ok(hub) => hub,
                Err(err) => {
                    tracing::warn!(%err, "mpris start");
                    return;
                }
            };
            loop {
                publish(&hub.conn).await;
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_has_required_keys_and_skips_missing_optionals() {
        assert!(metadata_map(None).is_empty());
        let full = MprisMeta {
            track_id: "/org/mde/X/1".into(),
            title: "T".into(),
            artists: vec!["A".into()],
            album: Some("Al".into()),
            length_us: Some(5_000_000),
            art_url: Some("file:///a.jpg".into()),
        };
        let m = metadata_map(Some(&full));
        for k in ["mpris:trackid", "mpris:length", "mpris:artUrl", "xesam:title", "xesam:artist", "xesam:album"] {
            assert!(m.contains_key(k), "{k}");
        }
        let sparse = MprisMeta { track_id: "/x".into(), title: "T".into(), ..Default::default() };
        let m = metadata_map(Some(&sparse));
        assert!(!m.contains_key("mpris:length") && !m.contains_key("mpris:artUrl") && !m.contains_key("xesam:album"));
    }

    #[test]
    fn loop_status_strings_match_the_mpris_spec() {
        assert_eq!(LoopStatus::None.as_str(), "None");
        assert_eq!(LoopStatus::Track.as_str(), "Track");
        assert_eq!(LoopStatus::Playlist.as_str(), "Playlist");
    }
}
