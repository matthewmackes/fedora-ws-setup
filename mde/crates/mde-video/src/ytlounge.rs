//! Control a TV's own YouTube app through YouTube's Lounge service (the "cast" protocol the YouTube
//! apps themselves use). The TV pulls the video from YouTube; this app only sends commands, so it is
//! never a media relay. Pairing needs the TV's screen id (see `mde_media_core::cast::youtube`).
//!
//! Wire facts, found by running them against a real TV: the lounge token goes in the query string
//! (the header form is rejected); a bind returns a session id and `gsessionid`; commands are
//! form-encoded `reqN_*` fields with a running `ofs`; events stream back from a long poll.

use crate::castctl::CastControl;
use anyhow::{bail, Context, Result};
use mde_media_core::cast::chromecast::MediaState;
use parking_lot::Mutex;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

const BIND: &str = "https://www.youtube.com/api/lounge/bc/bind";
const TOKEN_URL: &str = "https://www.youtube.com/api/lounge/pairing/get_lounge_token_batch";
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";

pub fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v))).collect::<Vec<_>>().join("&")
}

/// `{"screens":[{"loungeToken":"…"}]}` → the token.
pub fn parse_token(json: &str) -> Option<String> {
    let v: Value = serde_json::from_str(json).ok()?;
    v["screens"][0]["loungeToken"].as_str().filter(|t| !t.is_empty()).map(str::to_string)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub index: u32,
    pub name: String,
    pub arg: Value,
}

/// The poll/bind body: `<len>\n[[idx,["name",arg…]],…]` repeated. The numeric length lines are dropped and
/// the arrays are read as a JSON stream (the odd leading commas sit inside arrays, which is valid JSON).
pub fn parse_events(text: &str) -> Vec<Event> {
    let joined: String = text.lines().filter(|l| !l.trim().is_empty() && !l.trim().chars().all(|c| c.is_ascii_digit())).collect::<Vec<_>>().join("\n");
    let mut out = Vec::new();
    for v in serde_json::Deserializer::from_str(&joined).into_iter::<Value>().flatten() {
        for item in v.as_array().into_iter().flatten() {
            let (Some(idx), Some(body)) = (item[0].as_u64(), item[1].as_array()) else { continue };
            let Some(name) = body.first().and_then(|n| n.as_str()) else { continue };
            out.push(Event { index: idx as u32, name: name.to_string(), arg: body.get(1).cloned().unwrap_or(Value::Null) });
        }
    }
    out
}

/// Session ids from the bind reply (`["c","<sid>"…]` and `["S","<gsessionid>"]`).
pub fn parse_bind(text: &str) -> Option<(String, String)> {
    let mut sid = None;
    let mut g = None;
    for e in parse_events(text) {
        match e.name.as_str() {
            "c" => sid = e.arg.as_str().map(str::to_string),
            "S" => g = e.arg.as_str().map(str::to_string),
            _ => {}
        }
    }
    Some((sid?, g?))
}

/// YouTube player state codes → the cast state names the player already understands.
pub fn state_name(code: i64) -> &'static str {
    match code {
        1 => "PLAYING",
        2 => "PAUSED",
        0 => "IDLE",
        _ => "BUFFERING", // 3 buffering, -1 unstarted, 5 cued
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// Fold an `onStateChange` / `nowPlaying` event into the state. True if anything changed.
pub fn apply_event(st: &mut MediaState, e: &Event) -> bool {
    match e.name.as_str() {
        "onStateChange" | "nowPlaying" => {
            let mut changed = false;
            if let Some(code) = num(&e.arg["state"]) {
                let name = state_name(code as i64).to_string();
                if code as i64 == 0 {
                    st.idle_reason = Some("FINISHED".into());
                }
                changed |= st.player_state != name;
                st.player_state = name;
            }
            if let Some(t) = num(&e.arg["currentTime"]) {
                st.current_time = t;
                changed = true;
            }
            if let Some(d) = num(&e.arg["duration"]).filter(|d| *d > 0.0) {
                st.duration = Some(d);
            }
            changed
        }
        "onVolumeChanged" => {
            if let Some(v) = num(&e.arg["volume"]) {
                st.volume = Some(v / 100.0);
                return true;
            }
            false
        }
        _ => false,
    }
}

pub struct Lounge {
    name: String,
    token: String,
    sid: String,
    gsession: String,
    rid: AtomicU32,
    ofs: AtomicU32,
    aid: Arc<AtomicU32>,
    state: Arc<Mutex<MediaState>>,
    stop: Arc<AtomicBool>,
    /// For closing the TV's YouTube app when we stop.
    host: String,
    /// The video the TV says it is on, and the one we asked for. The TV may be mid-way through something else
    /// (its own queue or autoplay) when we connect, so state only counts once these agree.
    now_video: Arc<Mutex<String>>,
    wanted: Arc<Mutex<Option<String>>>,
}

fn http_err(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Status(c, _) => anyhow::anyhow!("YouTube answered HTTP {c}"),
        e => anyhow::anyhow!("could not reach YouTube ({})", e.kind()),
    }
}

impl Lounge {
    /// Pair with the TV whose YouTube app reported `screen_id`, and open a remote-control session.
    pub fn connect(name: &str, host: &str, screen_id: &str) -> Result<Lounge> {
        let tok_body = ureq::post(TOKEN_URL).set("User-Agent", UA).set("Origin", "https://www.youtube.com").set("Content-Type", "application/x-www-form-urlencoded")
            .timeout(Duration::from_secs(15)).send_string(&form(&[("screen_ids", screen_id)])).map_err(http_err)?.into_string()?;
        let token = parse_token(&tok_body).context("YouTube did not issue a pairing token for this TV")?;
        let device = uuid::Uuid::new_v4().to_string();
        let body = form(&[
            ("app", "web"), ("mdx-version", "3"), ("name", "Neighbourhood Video"), ("id", &device), ("device", "REMOTE_CONTROL"), ("capabilities", "que,dsdtr,atp"),
            ("method", "setPlaylist"), ("magnaKey", "cloudPairedDevice"), ("ui", ""),
            ("deviceContext", "user_agent=dummy&window_width_points=&window_height_points=&os_name=android&ms="), ("theme", "cl"), ("loungeIdToken", &token),
        ]);
        let url = format!("{BIND}?RID=1&VER=8&CVER=1&auth_failure_option=send_error");
        let reply = ureq::post(&url).set("User-Agent", UA).set("Origin", "https://www.youtube.com").set("Content-Type", "application/x-www-form-urlencoded")
            .timeout(Duration::from_secs(20)).send_string(&body).map_err(http_err)?.into_string()?;
        let (sid, gsession) = parse_bind(&reply).context("YouTube's reply had no session")?;
        let aid = reply_max_index(&reply);
        let l = Lounge {
            name: name.to_string(), token, sid, gsession, rid: AtomicU32::new(2), ofs: AtomicU32::new(0), aid: Arc::new(AtomicU32::new(aid)),
            state: Arc::new(Mutex::new(MediaState { player_state: "BUFFERING".into(), ..Default::default() })), stop: Arc::new(AtomicBool::new(false)), host: host.to_string(),
            now_video: Arc::new(Mutex::new(String::new())), wanted: Arc::new(Mutex::new(None)),
        };
        l.spawn_poller();
        Ok(l)
    }

    fn params(&self, rid: String, extra: &str) -> String {
        format!("{BIND}?VER=8&RID={rid}&SID={}&gsessionid={}&AID={}&CVER=1&auth_failure_option=send_error&loungeIdToken={}{extra}", urlencoding::encode(&self.sid), urlencoding::encode(&self.gsession), self.aid.load(Ordering::Relaxed), urlencoding::encode(&self.token))
    }

    fn command(&self, sc: &str, fields: &[(&str, &str)]) -> Result<()> {
        let ofs = self.ofs.fetch_add(1, Ordering::Relaxed);
        let mut owned: Vec<(String, String)> = vec![("count".into(), "1".into()), ("ofs".into(), ofs.to_string()), ("req0__sc".into(), sc.into())];
        for (k, v) in fields {
            owned.push((format!("req0_{k}"), (*v).to_string()));
        }
        let pairs: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let rid = self.rid.fetch_add(1, Ordering::Relaxed).to_string();
        ureq::post(&self.params(rid, "")).set("User-Agent", UA).set("Origin", "https://www.youtube.com").set("Content-Type", "application/x-www-form-urlencoded")
            .timeout(Duration::from_secs(15)).send_string(&form(&pairs)).map_err(http_err)?;
        Ok(())
    }

    /// Start `video_id` on the TV at `start_secs`, with the TV's own autoplay-next turned off.
    pub fn play_video(&self, video_id: &str, start_secs: f64) -> Result<()> {
        if video_id.len() != 11 {
            bail!("not a YouTube video id");
        }
        let t = format!("{start_secs:.0}");
        *self.wanted.lock() = Some(video_id.to_string());
        self.command("setPlaylist", &[("videoId", video_id), ("currentTime", &t), ("currentIndex", "-1"), ("audioOnly", "false"), ("videoIds", video_id), ("listId", ""), ("playerParams", "")])?;
        // The TV would otherwise carry on to a recommended video when this one ends.
        let _ = self.command("setAutoplayMode", &[("autoplayMode", "DISABLED")]);
        Ok(())
    }

    fn spawn_poller(&self) {
        use std::io::Read;
        let (state, stop, aid, now_video) = (self.state.clone(), self.stop.clone(), self.aid.clone(), self.now_video.clone());
        let (sid, g, tok) = (self.sid.clone(), self.gsession.clone(), self.token.clone());
        std::thread::spawn(move || {
            // The poll never "finishes": the server holds it open and streams events. Read as they arrive.
            let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(25)).build();
            let mut ci = 0;
            while !stop.load(Ordering::Relaxed) {
                let url = format!("{BIND}?VER=8&RID=rpc&SID={}&gsessionid={}&AID={}&CI={ci}&TYPE=xmlhttp&zx=nv&t=1&loungeIdToken={}", urlencoding::encode(&sid), urlencoding::encode(&g), aid.load(Ordering::Relaxed), urlencoding::encode(&tok));
                match agent.get(&url).set("User-Agent", UA).set("Origin", "https://www.youtube.com").call() {
                    Ok(r) => {
                        let mut reader = r.into_reader();
                        let (mut buf, mut chunk) = (Vec::<u8>::new(), [0u8; 4096]);
                        let mut seen = aid.load(Ordering::Relaxed);
                        while !stop.load(Ordering::Relaxed) {
                            match reader.read(&mut chunk) {
                                Ok(0) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&chunk[..n]);
                                    // Incomplete trailing chunks are skipped until more data arrives; indexes already
                                    // applied are skipped, so re-reading the buffer is safe.
                                    let events = parse_events(&String::from_utf8_lossy(&buf));
                                    let mut st = state.lock();
                                    for e in events.iter().filter(|e| e.index > seen) {
                                        if e.name == "nowPlaying" {
                                            if let Some(v) = e.arg["videoId"].as_str() {
                                                *now_video.lock() = v.to_string();
                                            }
                                        }
                                        apply_event(&mut st, e);
                                    }
                                    if let Some(m) = events.iter().map(|e| e.index).max() {
                                        seen = seen.max(m);
                                        aid.fetch_max(m, Ordering::Relaxed);
                                    }
                                }
                                // A read timeout just ends this poll; the next one picks up from `aid`.
                                Err(_) => break,
                            }
                        }
                        ci = 1;
                    }
                    Err(ureq::Error::Status(c, _)) if c == 400 || c == 401 || c == 404 || c == 410 => {
                        let mut st = state.lock();
                        st.player_state = "IDLE".into();
                        st.error = Some("the TV's YouTube session ended".into());
                        return;
                    }
                    Err(_) => std::thread::sleep(Duration::from_secs(2)),
                }
            }
        });
    }
}

fn reply_max_index(reply: &str) -> u32 {
    parse_events(reply).iter().map(|e| e.index).max().unwrap_or(0)
}

impl CastControl for Lounge {
    fn name(&self) -> &str {
        &self.name
    }
    fn state(&self) -> MediaState {
        let mut st = self.state.lock().clone();
        // Until the TV is on the video we asked for, whatever it reports belongs to something else.
        if let Some(want) = self.wanted.lock().as_ref() {
            if *self.now_video.lock() != *want {
                st.player_state = "BUFFERING".into();
                st.current_time = 0.0;
                st.duration = None;
            }
        }
        st
    }
    fn pause(&self) {
        let _ = self.command("pause", &[]);
    }
    fn play(&self) {
        let _ = self.command("play", &[]);
    }
    fn seek(&self, secs: f64) {
        let _ = self.command("seekTo", &[("newTime", &format!("{secs:.0}"))]);
    }
    fn stop(self: Box<Self>) {
        let _ = self.command("stopVideo", &[]);
        self.stop.store(true, Ordering::Relaxed);
        // Close the TV's YouTube app so it returns to its home screen.
        let _ = mde_media_core::cast::youtube::stop_app(&self.host);
    }
}

impl Drop for Lounge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape captured from a real bind.
    const BIND_REPLY: &str = "1582\n[[0,[\"c\",\"3BB8EC7CBFA68CFC\",\"\",8]]\n,[1,[\"S\",\"gsess-abc_123\"]]\n,[2,[\"loungeStatus\",{\"queueId\":\"q\",\"devices\":\"[{}]\"}]]\n,[3,[\"playlistModified\",{\"videoIds\":\"\"}]]\n]\n";

    /// The shape captured from a real event stream while a video started.
    const EVENTS: &str = "120\n[[4,[\"nowPlaying\",{\"videoId\":\"HOfdboHvshg\",\"state\":\"3\",\"currentTime\":\"0\",\"duration\":\"0\"}]]\n]\n200\n[[5,[\"onStateChange\",{\"currentTime\":\"0.511\",\"duration\":\"52.241\",\"state\":\"1\"}]]\n,[6,[\"onVolumeChanged\",{\"volume\":\"40\",\"muted\":\"false\"}]]\n,[7,[\"autoplayUpNext\",{\"videoId\":\"x\"}]]\n]\n";

    #[test]
    fn the_bind_reply_yields_session_ids_and_events_stream_across_several_length_prefixed_chunks() {
        // Merged from `the_bind_reply_yields_session_ids` and `events_stream_across_several_length_prefixed_chunks`; each runs in its own closure.
        (|| {
        assert_eq!(parse_bind(BIND_REPLY), Some(("3BB8EC7CBFA68CFC".into(), "gsess-abc_123".into())));
        assert_eq!(parse_bind("12\n[[0,[\"c\",\"only-sid\"]]]\n"), None, "a reply missing the gsessionid is unusable");
        assert_eq!(parse_bind("junk"), None);
        assert_eq!(reply_max_index(BIND_REPLY), 3);
    })();
        (|| {
        let ev = parse_events(EVENTS);
        assert_eq!(ev.iter().map(|e| (e.index, e.name.as_str())).collect::<Vec<_>>(), vec![(4, "nowPlaying"), (5, "onStateChange"), (6, "onVolumeChanged"), (7, "autoplayUpNext")]);
        assert_eq!(ev[1].arg["duration"], "52.241");
        assert!(parse_events("").is_empty() && parse_events("not json at all").is_empty());
    })();
    }

    #[test]
    fn state_follows_the_tv_and_tokens_parse_and_forms_encode() {
        // Merged from `state_follows_the_tv` and `tokens_parse_and_forms_encode`; each runs in its own closure.
        (|| {
        let mut st = MediaState::default();
        let ev = parse_events(EVENTS);
        for e in &ev {
            apply_event(&mut st, e);
        }
        assert_eq!((st.player_state.as_str(), st.current_time, st.duration, st.volume), ("PLAYING", 0.511, Some(52.241), Some(0.4)));
        let ended = Event { index: 9, name: "onStateChange".into(), arg: serde_json::json!({"state": "0", "currentTime": "52.2"}) };
        apply_event(&mut st, &ended);
        assert_eq!((st.player_state.as_str(), st.idle_reason.as_deref()), ("IDLE", Some("FINISHED")), "ended means finished");
        assert_eq!(state_name(2), "PAUSED");
        assert_eq!(state_name(3), "BUFFERING");
        assert_eq!(state_name(-1), "BUFFERING");
        assert!(!apply_event(&mut st, &Event { index: 1, name: "autoplayUpNext".into(), arg: Value::Null }), "unrelated events change nothing");
    })();
        (|| {
        assert_eq!(parse_token(r#"{"screens":[{"screenId":"s","loungeToken":"TOK","expiration":1}]}"#).as_deref(), Some("TOK"));
        assert_eq!(parse_token(r#"{"screens":[]}"#), None);
        assert_eq!(parse_token(r#"{"screens":[{"loungeToken":""}]}"#), None);
        assert_eq!(parse_token("junk"), None);
        assert_eq!(form(&[("a b", "c&d"), ("k", "")]), "a%20b=c%26d&k=");
    })();
    }

    fn lounge() -> Lounge {
        Lounge {
            name: "T".into(), token: "t".into(), sid: "s".into(), gsession: "g".into(), rid: AtomicU32::new(2), ofs: AtomicU32::new(0),
            aid: Arc::new(AtomicU32::new(0)), state: Arc::new(Mutex::new(MediaState::default())), stop: Arc::new(AtomicBool::new(true)), host: "h".into(),
            now_video: Arc::new(Mutex::new(String::new())), wanted: Arc::new(Mutex::new(None)),
        }
    }

    #[test]
    fn state_is_not_trusted_until_the_tv_is_on_the_video_we_asked_for_and_only_real_video_ids_are_sent() {
        // Merged from `state_is_not_trusted_until_the_tv_is_on_the_video_we_asked_for` and `only_real_video_ids_are_sent`; each runs in its own closure.
        (|| {
        let l = lounge();
        *l.state.lock() = MediaState { player_state: "PLAYING".into(), current_time: 90.0, duration: Some(6780.0), ..Default::default() };
        // Nothing requested yet: report what the TV says.
        assert_eq!(l.state().player_state, "PLAYING");
        // We ask for a video, but the TV is still on its own (autoplayed) one.
        *l.wanted.lock() = Some("HOfdboHvshg".into());
        *l.now_video.lock() = "someOtherVid".into();
        let st = l.state();
        assert_eq!((st.player_state.as_str(), st.current_time, st.duration), ("BUFFERING", 0.0, None), "another video's playback must not count as ours");
        // Once it is on ours, believe it.
        *l.now_video.lock() = "HOfdboHvshg".into();
        assert_eq!(l.state().player_state, "PLAYING");
        assert_eq!(l.state().duration, Some(6780.0));
    })();
        (|| {
        let l = lounge();
        assert!(l.play_video("short", 0.0).is_err(), "rejected before any network call");
        assert!(l.play_video("", 0.0).is_err());
    })();
    }
}
