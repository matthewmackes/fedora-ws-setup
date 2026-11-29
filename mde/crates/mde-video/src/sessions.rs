//! Cast to Jellyfin clients (a TV app, a phone, another computer) through the server's Sessions API.
//! The client plays the item from the server itself; this app sends commands and never touches the media.

use crate::castctl::CastControl;
use anyhow::{bail, Result};
use mde_media_core::cast::chromecast::MediaState;
use mde_media_core::jellyfin::Client;
use parking_lot::Mutex;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const TICKS: f64 = 10_000_000.0;

/// A Jellyfin client we can send playback to.
#[derive(Debug, Clone, PartialEq)]
pub struct Remote {
    pub session_id: String,
    pub device_name: String,
    pub client_name: String,
    pub user_name: String,
}

impl Remote {
    pub fn label(&self) -> String {
        if self.client_name.is_empty() { self.device_name.clone() } else { format!("{} ({})", self.device_name, self.client_name) }
    }
}

/// Sessions that can be controlled, excluding this app's own device.
pub fn parse_sessions(json: &str, my_device_id: &str) -> Vec<Remote> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    v.as_array()
        .map(|a| {
            a.iter()
                .filter(|s| s["SupportsRemoteControl"].as_bool().unwrap_or(false))
                .filter(|s| s["DeviceId"].as_str().unwrap_or("") != my_device_id)
                .filter_map(|s| {
                    Some(Remote {
                        session_id: s["Id"].as_str()?.to_string(),
                        device_name: s["DeviceName"].as_str().unwrap_or("Jellyfin device").to_string(),
                        client_name: s["Client"].as_str().unwrap_or("").to_string(),
                        user_name: s["UserName"].as_str().unwrap_or("").to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Read-only. Sessions seen in the last 16 minutes that this user may control.
pub fn list(client: &Client, my_device_id: &str) -> Result<Vec<Remote>> {
    let v = client.get(&format!("/Sessions?ControllableByUserId={}&ActiveWithinSeconds=960", client.user_id()))?;
    Ok(parse_sessions(&v.to_string(), my_device_id))
}

/// Ask a session to play `item_id` from `start_secs`.
pub fn play_on(client: &Client, session_id: &str, item_id: &str, start_secs: f64) -> Result<()> {
    let ticks = (start_secs.max(0.0) * TICKS) as u64;
    client.post_empty(&format!("/Sessions/{session_id}/Playing?playCommand=PlayNow&itemIds={item_id}&startPositionTicks={ticks}"))
}

/// Playstate commands: Pause, Unpause, Stop, Seek (with `seek_secs`).
pub fn command(client: &Client, session_id: &str, cmd: &str, seek_secs: Option<f64>) -> Result<()> {
    if !matches!(cmd, "Pause" | "Unpause" | "PlayPause" | "Stop" | "Seek") {
        bail!("unsupported playstate command {cmd}");
    }
    let q = match (cmd, seek_secs) {
        ("Seek", Some(s)) => format!("?seekPositionTicks={}", (s.max(0.0) * TICKS) as u64),
        ("Seek", None) => bail!("Seek needs a position"),
        _ => String::new(),
    };
    client.post_empty(&format!("/Sessions/{session_id}/Playing/{cmd}{q}"))
}

/// Fold one session's JSON into a `MediaState`. `None` if the session has nothing playing.
pub fn state_from_session(s: &Value) -> Option<MediaState> {
    let item = s.get("NowPlayingItem").filter(|i| !i.is_null())?;
    let ps = &s["PlayState"];
    Some(MediaState {
        media_session_id: None,
        player_state: if ps["IsPaused"].as_bool().unwrap_or(false) { "PAUSED" } else { "PLAYING" }.to_string(),
        current_time: ps["PositionTicks"].as_f64().unwrap_or(0.0) / TICKS,
        duration: item["RunTimeTicks"].as_f64().map(|t| t / TICKS),
        idle_reason: None,
        volume: ps["VolumeLevel"].as_f64().map(|v| v / 100.0),
        error: None,
    })
}

/// A live link to a Jellyfin client: polls its state, forwards commands.
pub struct JfCast {
    name: String,
    client: Client,
    session_id: String,
    state: Arc<Mutex<MediaState>>,
    stop: Arc<AtomicBool>,
}

/// How long to wait for the device to start before an empty session counts as "finished".
const STARTUP_GRACE: Duration = Duration::from_secs(12);

impl JfCast {
    pub fn start(client: &Client, remote: &Remote, item_id: &str, start_secs: f64) -> Result<JfCast> {
        play_on(client, &remote.session_id, item_id, start_secs)?;
        let state = Arc::new(Mutex::new(MediaState { player_state: "BUFFERING".into(), current_time: start_secs, ..Default::default() }));
        let stop = Arc::new(AtomicBool::new(false));
        let (c, sid, st, sp) = (client.clone(), remote.session_id.clone(), state.clone(), stop.clone());
        std::thread::spawn(move || {
            let began = Instant::now();
            let mut seen_playing = false;
            while !sp.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(2));
                let Ok(v) = c.get(&format!("/Sessions?ControllableByUserId={}&ActiveWithinSeconds=960", c.user_id())) else { continue };
                let mine = v.as_array().and_then(|a| a.iter().find(|s| s["Id"] == sid.as_str()));
                let mut s = st.lock();
                match mine {
                    None => {
                        s.player_state = "IDLE".into();
                        s.error = Some("the device is no longer connected to the server".into());
                    }
                    Some(sess) => match state_from_session(sess) {
                        Some(live) => {
                            seen_playing = true;
                            *s = live;
                        }
                        None if seen_playing => {
                            // It was playing and now has nothing: it finished (or the user stopped it there).
                            s.player_state = "IDLE".into();
                            s.idle_reason = Some("FINISHED".into());
                        }
                        None if began.elapsed() > STARTUP_GRACE => {
                            s.player_state = "IDLE".into();
                            s.error = Some("the device did not start playing".into());
                        }
                        None => s.player_state = "BUFFERING".into(),
                    },
                }
            }
        });
        Ok(JfCast { name: remote.label(), client: client.clone(), session_id: remote.session_id.clone(), state, stop })
    }
}

impl CastControl for JfCast {
    fn name(&self) -> &str {
        &self.name
    }
    fn state(&self) -> MediaState {
        self.state.lock().clone()
    }
    fn pause(&self) {
        let _ = command(&self.client, &self.session_id, "Pause", None);
    }
    fn play(&self) {
        let _ = command(&self.client, &self.session_id, "Unpause", None);
    }
    fn seek(&self, secs: f64) {
        let _ = command(&self.client, &self.session_id, "Seek", Some(secs));
    }
    fn stop(self: Box<Self>) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = command(&self.client, &self.session_id, "Stop", None);
    }
}

impl Drop for JfCast {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mde_media_core::jellyfin::{ClientInfo, Error, Http, Request, Response};

    const SESSIONS: &str = r#"[
      {"Id":"s-tv","DeviceId":"dev-tv","DeviceName":"Living Room TV","Client":"Jellyfin Android TV","UserName":"root","SupportsRemoteControl":true},
      {"Id":"s-me","DeviceId":"mde-video-host","DeviceName":"T480","Client":"NeighbourhoodVideo","SupportsRemoteControl":true},
      {"Id":"s-web","DeviceId":"dev-web","DeviceName":"Firefox","Client":"Jellyfin Web","SupportsRemoteControl":false},
      {"Id":"s-ph","DeviceId":"dev-ph","DeviceName":"Pixel","Client":"Jellyfin Android","SupportsRemoteControl":true},
      {"DeviceId":"no-id","SupportsRemoteControl":true}]"#;

    #[test]
    fn only_controllable_foreign_sessions_are_offered() {
        let r = parse_sessions(SESSIONS, "mde-video-host");
        assert_eq!(r.iter().map(|x| x.session_id.as_str()).collect::<Vec<_>>(), vec!["s-tv", "s-ph"], "not me, not read-only web, not id-less");
        assert_eq!(r[0].label(), "Living Room TV (Jellyfin Android TV)");
        assert!(parse_sessions("junk", "x").is_empty() && parse_sessions("{}", "x").is_empty());
    }

    struct Rec(Mutex<Vec<(String, String)>>);
    impl Http for Rec {
        fn send(&self, r: &Request) -> std::result::Result<Response, Error> {
            self.0.lock().push((r.method.to_string(), r.url.clone()));
            Ok(Response { status: 204, content_type: String::new(), body: vec![] })
        }
    }

    #[test]
    fn commands_hit_the_documented_endpoints_with_ticks_and_session_state_maps_to_cast_state() {
        // Merged from `commands_hit_the_documented_endpoints_with_ticks` and `session_state_maps_to_cast_state`; each runs in its own closure.
        (|| {
        let rec = Arc::new(Rec(Mutex::new(vec![])));
        let c = Client::with_http("http://jf", ClientInfo::new("T", "d"), rec.clone()).with_session("t", "u");
        play_on(&c, "S1", "ITEM", 90.5).unwrap();
        command(&c, "S1", "Pause", None).unwrap();
        command(&c, "S1", "Unpause", None).unwrap();
        command(&c, "S1", "Seek", Some(30.0)).unwrap();
        command(&c, "S1", "Stop", None).unwrap();
        let log = rec.0.lock().clone();
        assert_eq!(log[0], ("POST".into(), "http://jf/Sessions/S1/Playing?playCommand=PlayNow&itemIds=ITEM&startPositionTicks=905000000".into()));
        assert_eq!(log[1].1, "http://jf/Sessions/S1/Playing/Pause");
        assert_eq!(log[2].1, "http://jf/Sessions/S1/Playing/Unpause");
        assert_eq!(log[3].1, "http://jf/Sessions/S1/Playing/Seek?seekPositionTicks=300000000");
        assert_eq!(log[4].1, "http://jf/Sessions/S1/Playing/Stop");
        assert!(command(&c, "S1", "Seek", None).is_err() && command(&c, "S1", "Format", None).is_err(), "unknown or incomplete commands are refused");
    })();
        (|| {
        let playing: Value = serde_json::from_str(r#"{"NowPlayingItem":{"Id":"i","RunTimeTicks":6000000000},"PlayState":{"PositionTicks":1200000000,"IsPaused":false,"VolumeLevel":40}}"#).unwrap();
        let st = state_from_session(&playing).unwrap();
        assert_eq!((st.player_state.as_str(), st.current_time, st.duration, st.volume), ("PLAYING", 120.0, Some(600.0), Some(0.4)));
        let paused: Value = serde_json::from_str(r#"{"NowPlayingItem":{"Id":"i"},"PlayState":{"PositionTicks":0,"IsPaused":true}}"#).unwrap();
        assert_eq!(state_from_session(&paused).unwrap().player_state, "PAUSED");
        assert!(state_from_session(&serde_json::json!({"NowPlayingItem": null})).is_none());
        assert!(state_from_session(&serde_json::json!({})).is_none());
    })();
    }
}
