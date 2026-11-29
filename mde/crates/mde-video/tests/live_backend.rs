//! Live, READ-ONLY checks of the Jellyfin video backend against a real server.
//!   NV_LIVE_JELLYFIN=http://host:8096  NV_LIVE_USER=name  NV_LIVE_PASS_FILE=/path
//! Skipped when unset. Never writes watched/favourite/progress state: it only calls
//! GET endpoints plus PlaybackInfo (which just returns a plan), then logs out.

use mde_media_core::jellyfin::{Client, ClientInfo};
use nv::backend::*;
use nv::model::*;
use nv::profile::{device_profile, Capabilities};

fn signed_in() -> Option<JellyfinVideo> {
    let base = std::env::var("NV_LIVE_JELLYFIN").ok()?;
    let user = std::env::var("NV_LIVE_USER").ok()?;
    let pass = std::fs::read_to_string(std::env::var("NV_LIVE_PASS_FILE").ok()?).ok()?;
    let mut c = Client::new(&base, ClientInfo::new("NV-LiveTest", "nv-live-test"));
    c.authenticate_by_name(&user, pass.trim_end_matches(['\n', '\r'])).expect("sign in");
    Some(JellyfinVideo::new("live", c))
}

fn done(mut be: JellyfinVideo) {
    // JellyfinVideo owns the client; sign out via a clone so the token is revoked.
    let mut c = be.client().clone();
    c.logout().expect("logout");
    let _ = &mut be;
}

#[test]
fn browse_everything_read_only_and_playback_plan_from_the_real_profile_is_fetchable() {
    // Merged from `browse_everything_read_only` and `playback_plan_from_the_real_profile_is_fetchable`; each runs in its own closure.
    (|| {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };

    let libs = be.libraries().unwrap();
    eprintln!("libraries: {:?}", libs.iter().map(|l| (&l.name, &l.collection_type)).collect::<Vec<_>>());
    assert!(libs.iter().any(|l| l.collection_type == "movies"), "expected a movies library");
    assert!(libs.iter().all(|l| l.collection_type != "music"), "music is not a video library");

    let movies = libs.iter().find(|l| l.collection_type == "movies").unwrap();
    let page = be
        .items(&ItemQuery { parent_id: Some(movies.id.clone()), kinds: vec![ItemKind::Movie], limit: 25, ..Default::default() })
        .unwrap();
    eprintln!("movies: total={} first page={}", page.total, page.items.len());
    assert!(page.total >= page.items.len() as u64 && !page.items.is_empty());
    let first = &page.items[0];
    assert_eq!(first.kind, ItemKind::Movie);
    assert!(!first.title.is_empty() && !first.id.is_empty());

    let detail = be.item(&first.id).unwrap();
    eprintln!("detail: {:?} {:?} {:?} {:?}", detail.title, detail.year, detail.media.resolution_label(), detail.media.video_codec);
    assert_eq!(detail.id, first.id);

    // Sorting + filtering are honoured by the server.
    let recent = be
        .items(&ItemQuery { parent_id: Some(movies.id.clone()), kinds: vec![ItemKind::Movie], sort_by: Some("DateCreated".into()), descending: true, limit: 5, ..Default::default() })
        .unwrap();
    assert!(recent.items.windows(2).all(|w| w[0].added >= w[1].added), "newest first");

    let hits = be.search(&first.title.chars().take(4).collect::<String>(), 10).unwrap();
    assert!(!hits.is_empty(), "search finds something for a title prefix");

    // Shelves must not error even when empty.
    let _ = be.resume(10).unwrap();
    let _ = be.next_up(10).unwrap();
    let latest = be.latest(&movies.id, 10).unwrap();
    assert!(!latest.is_empty());
    let sim = be.similar(&first.id, 5).unwrap();
    eprintln!("resume/next/latest/similar ok (similar={})", sim.len());

    // TV: series → seasons → episodes.
    if let Some(tv) = libs.iter().find(|l| l.collection_type == "tvshows") {
        let series = be.items(&ItemQuery { parent_id: Some(tv.id.clone()), kinds: vec![ItemKind::Series], limit: 5, ..Default::default() }).unwrap();
        if let Some(show) = series.items.first() {
            let seasons = be.seasons(&show.id).unwrap();
            let eps = be.episodes(&show.id, seasons.first().map(|s| s.id.as_str())).unwrap();
            eprintln!("series {:?}: {} seasons, first season has {} episodes", show.title, seasons.len(), eps.len());
            assert!(seasons.iter().all(|s| s.kind == ItemKind::Season));
            assert!(eps.iter().all(|e| e.kind == ItemKind::Episode));
            if let Some(e) = eps.first() {
                assert!(e.episode_number.is_some() && e.series_name.is_some(), "{e:?}");
            }
        }
    }
    done(be);
})();
    (|| {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let libs = be.libraries().unwrap();
    let movies = libs.iter().find(|l| l.collection_type == "movies").unwrap();
    let page = be.items(&ItemQuery { parent_id: Some(movies.id.clone()), kinds: vec![ItemKind::Movie], limit: 3, ..Default::default() }).unwrap();
    let caps = Capabilities::probe();
    let profile = device_profile(&caps, 0);

    for it in &page.items {
        let auto = be.playback_info(&it.id, &profile, &PlayOpts::default()).unwrap();
        eprintln!("{:?}: auto -> {:?} {:?} reasons={:?} audio={} subs={}", it.title, auto.method, auto.container, auto.transcode_reasons, auto.audio.len(), auto.subtitles.len());
        assert!(auto.url.starts_with("http") && !auto.play_session_id.is_empty());

        // Forcing transcode must yield an HLS plan with the cap applied.
        let tr = be
            .playback_info(&it.id, &profile, &PlayOpts { mode: nv_mode_transcode(), max_bitrate: 4_000_000, ..Default::default() })
            .unwrap();
        assert_eq!(tr.method, PlayMethod::Transcode, "forced transcode: {tr:?}");
        assert!(tr.url.contains("m3u8"), "{}", tr.url);
    }

    // The direct-play URL really serves bytes (Range request of the first KiB only).
    let it = &page.items[0];
    let plan = be.playback_info(&it.id, &profile, &PlayOpts { mode: nv_mode_direct(), ..Default::default() }).unwrap();
    let resp = ureq::get(&plan.url).set("Range", "bytes=0-1023").call().expect("range fetch");
    assert!(resp.status() == 206 || resp.status() == 200, "status {}", resp.status());
    let mut buf = Vec::new();
    use std::io::Read;
    resp.into_reader().take(2048).read_to_end(&mut buf).unwrap();
    assert!(!buf.is_empty() && buf.len() <= 2048);
    eprintln!("direct play URL served {} bytes", buf.len());

    // Segments API is optional: must not error either way.
    let _ = be.segments(&it.id).unwrap();
    done(be);
})();
}

fn nv_mode_transcode() -> mde_media_core::model::TranscodeMode {
    mde_media_core::model::TranscodeMode::Transcode
}
fn nv_mode_direct() -> mde_media_core::model::TranscodeMode {
    mde_media_core::model::TranscodeMode::Direct
}

#[test]
fn images_are_served_and_connect_saves_a_token_then_reuses_it_and_recovers_when_it_is_revoked() {
    // Merged from `images_are_served` and `connect_saves_a_token_then_reuses_it_and_recovers_when_it_is_revoked`; each runs in its own closure.
    (|| {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let libs = be.libraries().unwrap();
    let movies = libs.iter().find(|l| l.collection_type == "movies").unwrap();
    let page = be.items(&ItemQuery { parent_id: Some(movies.id.clone()), kinds: vec![ItemKind::Movie], limit: 10, ..Default::default() }).unwrap();
    let with_art = page.items.iter().find(|i| i.has_primary).expect("a movie with a poster");
    let url = be.image_url(&with_art.id, "Primary", 0, 300).unwrap();
    let resp = ureq::get(&url).call().expect("poster");
    assert!(resp.content_type().starts_with("image/"), "{}", resp.content_type());
    done(be);
})();
    (|| {
    use nv::auth::*;
    use nv::places::{Candidate, Origin};
    let (Ok(base), Ok(user), Ok(pf)) = (std::env::var("NV_LIVE_JELLYFIN"), std::env::var("NV_LIVE_USER"), std::env::var("NV_LIVE_PASS_FILE")) else {
        return eprintln!("skipped: NV_LIVE_* not set");
    };
    let pass = std::fs::read_to_string(pf).unwrap();
    let pass = pass.trim_end_matches(['\n', '\r']);
    let c = Candidate {
        id: "live".into(), name: "live".into(), kind: mde_media_core::model::BackendKind::Jellyfin, base_url: base, username: user,
        origin: Origin::Manual, credential_file: String::new(), credential_scope: String::new(), reachable: None,
    };
    let dir = std::env::temp_dir().join(format!("nv-live-sessions-{}", std::process::id()));
    let store = SessionStore::at(dir.clone());

    // No password anywhere: asks.
    assert!(matches!(connect(&c, None, &store).unwrap(), Connect::NeedPassword));
    // With a password: signs in and saves.
    let Connect::Ready(be1) = connect(&c, Some(pass), &store).unwrap() else { panic!("expected ready") };
    let saved = store.load(&c.base_url, &c.username).expect("token saved");
    // Second connect needs no password: reuses the token.
    let Connect::Ready(be2) = connect(&c, None, &store).unwrap() else { panic!("token reuse failed") };
    assert_eq!(be2.client().token(), saved.token);
    // Revoke it server-side; the next connect must notice, forget it, and ask again.
    sign_out(&be1, &c, &SessionStore::at(std::env::temp_dir().join("nv-unused")));
    assert!(matches!(connect(&c, None, &store).unwrap(), Connect::NeedPassword));
    assert!(store.load(&c.base_url, &c.username).is_none(), "revoked token was forgotten");
    // And a fresh password sign-in works again, then clean up.
    let Connect::Ready(be3) = connect(&c, Some(pass), &store).unwrap() else { panic!() };
    sign_out(&be3, &c, &store);
    let _ = std::fs::remove_dir_all(dir);
})();
}

#[test]
fn transcode_playlist_is_actually_fetchable() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let libs = be.libraries().unwrap();
    let movies = libs.iter().find(|l| l.collection_type == "movies").unwrap();
    let page = be.items(&ItemQuery { parent_id: Some(movies.id.clone()), kinds: vec![ItemKind::Movie], limit: 2, ..Default::default() }).unwrap();
    let profile = device_profile(&Capabilities::probe(), 0);
    let it = &page.items[0];
    let plan = be.playback_info(&it.id, &profile, &PlayOpts { mode: nv_mode_transcode(), max_bitrate: 4_000_000, ..Default::default() }).unwrap();
    let redacted = plan.url.replace(be.client().token(), "<TOKEN>");
    eprintln!("transcode url: {redacted}");
    let r = ureq::get(&plan.url).call();
    let r = match r {
        Ok(resp) => {
            eprintln!("status {} type {}", resp.status(), resp.content_type());
            Ok(resp)
        }
        Err(ureq::Error::Status(c, resp)) => {
            eprintln!("status {c}: {:?}", resp.into_string().map(|s| s.chars().take(200).collect::<String>()));
            Err("HTTP error status".to_string())
        }
        Err(e) => Err(format!("transport: {e}")),
    };
    let body = r.expect("transcode playlist must be fetchable").into_string().unwrap();
    assert!(body.starts_with("#EXTM3U"), "not an HLS playlist: {}", body.chars().take(80).collect::<String>());
    done(be);
}

/// Needs the network and yt-dlp: opt in with NV_LIVE_YOUTUBE=1. No account involved.
/// Resolves a Creative-Commons video with this machine's decoder policy, then PLAYS it through the
/// two-source pipeline (fake sinks) and checks that time advances and the hardware decoder is used.
#[test]
fn youtube_resolves_and_plays_through_the_two_source_pipeline() {
    if std::env::var("NV_LIVE_YOUTUBE").is_err() {
        return eprintln!("skipped: NV_LIVE_YOUTUBE not set");
    }
    use gstreamer as gst;
    use gst::prelude::*;
    use nv::player::{PlayState, Player, PlayerEvent};
    use nv::youtube::*;
    let hits = search("blender sintel trailer", 3).expect("search");
    assert!(!hits.is_empty() && hits[0].id.starts_with("yt:"));
    let caps = nv::profile::Capabilities::probe();
    let policy = HwPolicy::from_caps(&caps, 0);
    let cache = ResolveCache::default();
    let id = video_id(&hits[0].id).unwrap();
    let r = resolve(&cache, id, &policy).unwrap_or_else(|e| panic!("resolve: {}", e.message()));
    eprintln!("youtube: {:?} -> format {} {} {}p, audio {:?}, {} captions, live={}", r.info.title, r.choice.video_id, r.choice.family, r.choice.height, r.choice.audio_id, r.info.captions.len(), r.info.is_live);
    assert!(r.choice.streams.audio.is_some(), "separate audio stream");
    assert!(policy.allow.iter().any(|(f, _)| *f == r.choice.family), "only a codec this machine decodes well");
    assert_eq!(resolve(&cache, id, &policy).unwrap(), r, "second call is served from the cache");

    let p = Player::headless().unwrap();
    let v = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    let a = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    p.enable_split(v, Some(a)).unwrap();
    p.set_av_uris(&r.choice.streams.video, r.choice.streams.audio.as_deref().unwrap()).unwrap();
    p.pause().unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(25);
    let mut paused = false;
    while std::time::Instant::now() < end && !paused {
        for e in p.poll_events() {
            match e {
                PlayerEvent::State(PlayState::Paused) => paused = true,
                PlayerEvent::Error(e) => panic!("playback error: {e}"),
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(paused, "never prerolled");
    p.play().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(6));
    for e in p.poll_events() {
        if let PlayerEvent::Error(e) = e {
            panic!("playback error: {e}");
        }
    }
    let pos = p.position_secs();
    eprintln!("youtube: position after ~6 s of playing = {pos:.1}, hardware decode = {}", p.hw_decode());
    assert!(pos > 3.0, "time did not advance: {pos}");
    if r.choice.family == "h264" || r.choice.family == "vp9" {
        assert!(p.hw_decode(), "expected a VA decoder in the pipeline: {:?}", p.element_names());
    }
    p.stop();
}

/// Needs the network: opt in with NV_LIVE_PLUTO=1. Read-only; prints no session data.
#[test]
fn pluto_session_channels_guide_and_stream_work_live() {
    if std::env::var("NV_LIVE_PLUTO").is_err() {
        return eprintln!("skipped: NV_LIVE_PLUTO not set");
    }
    use nv::pluto::*;
    let now = chrono::Utc::now();
    let s = start_session(now.timestamp()).expect("session");
    assert!(s.is_fresh(now.timestamp()));
    let channels = s.channels().expect("channels");
    let cats = s.categories().expect("categories");
    let playable = filter(&channels, "", None);
    eprintln!("pluto: {} channels ({} playable), {} categories", channels.len(), playable.len(), cats.len());
    assert!(playable.len() > 50 && !cats.is_empty());
    let ids: Vec<String> = playable.iter().take(60).map(|c| c.id.clone()).collect();
    let guide = s.guide(&ids, now, 120);
    let with_now = ids.iter().filter(|id| guide.get(*id).and_then(|p| now_next(p, now.timestamp()).0).is_some()).count();
    eprintln!("pluto: {with_now}/{} channels have a program on now", ids.len());
    assert!(with_now > ids.len() / 2, "most channels should have a program on now");
    // The playlist itself: HLS, with variants, and ads enabled in the request.
    let url = s.stream_url(&playable[0].id);
    assert!(url.contains("serverSideAds=true"));
    let body = ureq::get(&url).call().expect("playlist").into_string().unwrap();
    assert!(body.starts_with("#EXTM3U") && body.contains("#EXT-X-STREAM-INF"), "not an HLS master playlist");
    eprintln!("pluto: HLS master playlist ok ({} variants)", body.matches("#EXT-X-STREAM-INF").count());
}

/// READ-ONLY: audits the real server's transcoding settings and prints the recommendations.
/// It never calls `apply` or `revert` (those change the server; see `NV_LIVE_TUNING_APPLY`).
#[test]
fn server_tuning_audit_is_read_only_and_sensible() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    use nv::tuning::*;
    let state = audit(be.client()).expect("audit");
    eprintln!("tuning: server {} admin={}", state.version, state.is_admin);
    assert!(!state.version.is_empty());
    for gpu in [ServerGpu::Unknown, ServerGpu::None] {
        for r in recommend(&state, gpu) {
            eprintln!("tuning[{gpu:?}]: {:?} {} ({} change(s))", r.severity, r.title, r.changes.len());
            for c in &r.changes {
                eprintln!("    {}", describe(c));
            }
        }
    }
    // Whatever the server's settings are, "unknown GPU" must never propose a hardware change.
    assert!(recommend(&state, ServerGpu::Unknown).iter().filter(|r| r.id == "hardware").all(|r| r.changes.is_empty()));
    done(be);
}

/// READ-ONLY: the Chromecast profile must produce a plan the server can really serve.
#[test]
fn chromecast_profile_plans_are_h264_and_fetchable() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let libs = be.libraries().unwrap();
    let movies = libs.iter().find(|l| l.collection_type == "movies").unwrap();
    let profile = nv::profile::chromecast_profile(0);
    // A few titles, including the 4K HEVC HDR one (it must NOT direct-play to a Chromecast).
    let mut checked = 0;
    for term in ["Sisu", "2 Fast 2 Furious", "The 2nd"] {
        for it in be.search(term, 5).unwrap().iter().filter(|i| i.kind == ItemKind::Movie).take(1) {
            let plan = be.playback_info(&it.id, &profile, &PlayOpts::default()).unwrap();
            eprintln!("chromecast plan: {:?} -> {:?} {:?} reasons={:?}", it.title, plan.method, plan.container, plan.transcode_reasons);
            let r = ureq::get(&plan.url).set("Range", "bytes=0-1023").call();
            let ok = matches!(&r, Ok(x) if x.status() == 200 || x.status() == 206);
            assert!(ok, "{} is not fetchable", it.title);
            if it.title.starts_with("Sisu") {
                assert_eq!(plan.method, PlayMethod::Transcode, "4K HEVC HDR must be transcoded for a Chromecast");
            }
            checked += 1;
        }
    }
    let _ = movies;
    assert!(checked >= 2);
    done(be);
}

/// CHANGES THE SERVER, then restores it. Opt-in: NV_LIVE_TUNING_CYCLE=1.
/// Applies ONLY the tone-mapping recommendation, verifies it stuck, reverts from the backup, and
/// asserts the encoding settings are exactly what they were. The revert is guaranteed by a drop guard.
#[test]
fn tuning_apply_then_revert_cycle() {
    if std::env::var("NV_LIVE_TUNING_CYCLE").is_err() {
        return eprintln!("skipped: NV_LIVE_TUNING_CYCLE not set");
    }
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    use nv::tuning::*;
    let client = be.client().clone();
    let before = audit(&client).expect("audit");
    assert!(before.is_admin);
    let original = before.encoding.clone();
    let recs = recommend(&before, ServerGpu::Unknown);
    let Some(tm) = recs.iter().find(|r| r.id == "tonemapping") else { return eprintln!("tuning: tone-mapping is already on; nothing to cycle") };
    eprintln!("tuning: applying only {:?}", tm.changes.iter().map(describe).collect::<Vec<_>>());

    // Guard: whatever happens below, put the original settings back.
    struct Restore<'a>(&'a mde_media_core::jellyfin::Client, serde_json::Value);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            let _ = self.0.post_json("/System/Configuration/encoding", self.1.clone());
        }
    }
    let _guard = Restore(&client, original.clone());

    let dir = std::env::temp_dir().join(format!("nv-tuning-cycle-{}", std::process::id()));
    let done_apply = apply(&client, "live-cycle", &before, &[tm], &dir, chrono::Utc::now().timestamp()).expect("apply");
    assert!(done_apply.not_applied.is_empty(), "server ignored: {:?}", done_apply.not_applied);
    let mid = audit(&client).unwrap();
    assert_eq!(mid.encoding["EnableTonemapping"], serde_json::json!(true), "tone-mapping is on");
    for (k, v) in original.as_object().unwrap() {
        if k != "EnableTonemapping" {
            assert_eq!(&mid.encoding[k.as_str()], v, "apply changed an unselected key: {k}");
        }
    }
    eprintln!("tuning: applied and verified; only EnableTonemapping differs");

    revert(&client, &done_apply.backup).expect("revert");
    let after = audit(&client).unwrap();
    assert_eq!(after.encoding, original, "the settings must be exactly as they were");
    eprintln!("tuning: reverted; settings identical to the original");
    let _ = std::fs::remove_dir_all(dir);
    done(be);
}

/// READ-ONLY: which Jellyfin clients could this app send playback to? Lists, never plays.
#[test]
fn jellyfin_sessions_can_be_listed() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let remotes = nv::sessions::list(be.client(), "some-other-device").expect("list sessions");
    eprintln!("sessions: {} controllable client(s)", remotes.len());
    for r in &remotes {
        eprintln!("  {} (user {})", r.label(), r.user_name);
    }
    done(be);
}

/// Uses a THROWAWAY second client that opens a WebSocket like a real Jellyfin TV app (no real device
/// is touched). The app must see it as controllable, the server must accept play / pause / seek / stop,
/// and the "TV" must RECEIVE those commands with the right item and start position.
#[test]
fn jellyfin_session_commands_reach_the_client() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let base = std::env::var("NV_LIVE_JELLYFIN").unwrap();
    let user = std::env::var("NV_LIVE_USER").unwrap();
    let pass = std::fs::read_to_string(std::env::var("NV_LIVE_PASS_FILE").unwrap()).unwrap();
    let mut tv = Client::new(&base, ClientInfo::new("NV-Throwaway-TV", "nv-throwaway-tv"));
    tv.authenticate_by_name(&user, pass.trim_end_matches(['\n', '\r'])).unwrap();

    // Open the socket a real client holds. This is what makes a session remote-controllable.
    let ws_url = format!("ws://{}/socket?api_key={}&deviceId=nv-throwaway-tv", base.trim_start_matches("http://"), tv.token());
    let (mut ws, _) = tungstenite::connect(ws_url).expect("websocket");
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_mut() {
        s.set_read_timeout(Some(std::time::Duration::from_millis(300))).unwrap();
    }
    tv.post_json("/Sessions/Capabilities/Full", serde_json::json!({"PlayableMediaTypes": ["Video"], "SupportedCommands": ["DisplayMessage", "SetVolume"], "SupportsMediaControl": true})).unwrap_or_else(|e| panic!("capabilities: {e:#}"));

    let remotes = nv::sessions::list(be.client(), "nv-live-test").unwrap();
    let fake = remotes.iter().find(|r| r.client_name == "NV-Throwaway-TV").unwrap_or_else(|| panic!("throwaway client not listed: {remotes:?}"));
    eprintln!("sessions: listed the throwaway client as {:?}", fake.label());
    let libs = be.libraries().unwrap();
    let movies = libs.iter().find(|l| l.collection_type == "movies").unwrap();
    let item = be.items(&ItemQuery { parent_id: Some(movies.id.clone()), kinds: vec![ItemKind::Movie], limit: 1, ..Default::default() }).unwrap().items.remove(0);

    nv::sessions::play_on(be.client(), &fake.session_id, &item.id, 12.0).expect("play accepted");
    nv::sessions::command(be.client(), &fake.session_id, "Pause", None).expect("pause accepted");
    nv::sessions::command(be.client(), &fake.session_id, "Unpause", None).expect("unpause accepted");
    nv::sessions::command(be.client(), &fake.session_id, "Seek", Some(30.0)).expect("seek accepted");
    nv::sessions::command(be.client(), &fake.session_id, "Stop", None).expect("stop accepted");

    // What the "TV" received, in order.
    let mut got: Vec<(String, serde_json::Value)> = Vec::new();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(4);
    while std::time::Instant::now() < end && got.len() < 5 {
        if let Ok(tungstenite::Message::Text(t)) = ws.read() {
            let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
            if let Some(ty) = v["MessageType"].as_str().filter(|t| matches!(*t, "Play" | "Playstate")) {
                got.push((ty.to_string(), v["Data"].clone()));
            }
        }
    }
    eprintln!("sessions: the client received {} message(s): {:?}", got.len(), got.iter().map(|(t, d)| format!("{t}:{}", d["Command"].as_str().unwrap_or(d["PlayCommand"].as_str().unwrap_or("?")))).collect::<Vec<_>>());
    let play = got.iter().find(|(t, _)| t == "Play").expect("the client never received Play");
    assert_eq!(play.1["ItemIds"][0], item.id.as_str(), "wrong item");
    assert_eq!(play.1["StartPositionTicks"], 120_000_000u64, "12 s start position");
    let cmds: Vec<&str> = got.iter().filter(|(t, _)| t == "Playstate").filter_map(|(_, d)| d["Command"].as_str()).collect();
    assert_eq!(cmds, vec!["Pause", "Unpause", "Seek", "Stop"], "commands arrive in order");
    let seek = got.iter().find(|(_, d)| d["Command"] == "Seek").unwrap();
    assert_eq!(seek.1["SeekPositionTicks"], 300_000_000u64);

    let _ = ws.close(None);
    tv.logout().unwrap();
    done(be);
}

/// Needs the network: opt in with NV_LIVE_YOUTUBE=1. Asks the real SponsorBlock service (hash-prefix query).
#[test]
fn sponsorblock_answers_a_hash_prefix_query() {
    if std::env::var("NV_LIVE_YOUTUBE").is_err() {
        return eprintln!("skipped: NV_LIVE_YOUTUBE not set");
    }
    let segs = nv::sponsorblock::fetch("dQw4w9WgXcQ").expect("SponsorBlock reachable (a 404 means no segments, which is fine)");
    eprintln!("sponsorblock: {} segment(s) for the test video: {:?}", segs.len(), segs.iter().map(|s| (s.category.api_name(), s.start as u32, s.end as u32)).collect::<Vec<_>>());
    assert!(segs.windows(2).all(|w| w[0].end <= w[1].start), "sorted and non-overlapping");
    // A video that is known to have segments (a music video with a non-music intro): real data through the parser.
    let real = nv::sponsorblock::fetch("kJQP7kiw5Fk").expect("fetch");
    eprintln!("sponsorblock: real video has {:?}", real.iter().map(|s| (s.category.api_name(), s.start as u32, s.end as u32)).collect::<Vec<_>>());
    assert!(real.iter().any(|s| s.category == nv::sponsorblock::Category::OffTopic && s.start == 0.0), "expected the non-music intro segment");
}

/// Needs the network: opt in with NV_LIVE_YOUTUBE=1. A PUBLIC channel's RSS feed: no account, no cookies.
#[test]
fn channel_rss_feed_works_for_a_public_channel() {
    if std::env::var("NV_LIVE_YOUTUBE").is_err() {
        return eprintln!("skipped: NV_LIVE_YOUTUBE not set");
    }
    // The Blender Foundation's channel and another public one; the second also proves one failure does not sink the feed.
    let ids = vec!["UCSMOQeBJ2RAnuFungnQOxLg".to_string(), "UC_this_channel_does_not_exist_xx".to_string()];
    let feed = nv::ytfeed::build_feed(&ids, 20);
    eprintln!("feed: {} videos; newest: {:?}", feed.len(), feed.first().map(|e| (&e.channel, &e.title, e.published)));
    assert!(!feed.is_empty(), "the real channel should have videos");
    assert!(feed.windows(2).all(|w| w[0].published >= w[1].published), "newest first");
    assert!(feed.iter().all(|e| !e.video_id.is_empty() && !e.title.is_empty()));
}

/// Needs the network and yt-dlp: opt in with NV_LIVE_YOUTUBE=1. No account: resolves a public @handle.
#[test]
fn a_channel_handle_resolves_to_a_channel_id() {
    if std::env::var("NV_LIVE_YOUTUBE").is_err() {
        return eprintln!("skipped: NV_LIVE_YOUTUBE not set");
    }
    let c = nv::ytaccount::resolve_channel("@BlenderOfficial").expect("resolve a public channel");
    eprintln!("channel: {:?} -> {}", c.name, c.id);
    assert_eq!(c.id, "UCSMOQeBJ2RAnuFungnQOxLg", "the Blender Foundation channel");
    assert!(nv::ytaccount::resolve_channel("@definitely-not-a-real-channel-zzzqqq").is_err(), "an unknown channel is an error, not a made-up id");
    let entries = nv::ytfeed::fetch_channel(&c.id).expect("its public feed");
    assert!(!entries.is_empty(), "the resolved id works with the RSS feed");
}

/// Needs the network: opt in with NV_LIVE_YTDLP_UPDATE=1. Downloads the real latest yt-dlp (~35 MB) into a
/// TEMP dir only, verifies its published checksum and runs it. Never touches the installed yt-dlp.
#[test]
fn ytdlp_update_downloads_verifies_and_runs() {
    if std::env::var("NV_LIVE_YTDLP_UPDATE").is_err() {
        return eprintln!("skipped: NV_LIVE_YTDLP_UPDATE not set");
    }
    use nv::ytupkeep::*;
    let rel = latest().expect("latest release");
    let dir = std::env::temp_dir().join(format!("nv-ytdlp-test-{}", std::process::id()));
    let bin = install(&rel, &dir).expect("install (checksum verified)");
    let v = version_of(&bin).expect("the downloaded binary runs");
    eprintln!("ytdlp: latest release {} installed to a temp dir, runs as {v}", rel.tag);
    assert!(!is_older(&v, &rel.tag), "the installed version should be the release");
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&bin).unwrap().permissions()) & 0o777, 0o755);
    let _ = std::fs::remove_dir_all(dir);
}

/// Needs the network, yt-dlp and ffmpeg: opt in with NV_LIVE_YOUTUBE=1. Downloads a short Creative-Commons
/// video into a TEMP dir, then checks that it is a real MP4 with video + audio streams.
#[test]
fn a_youtube_video_downloads_as_one_playable_mp4() {
    if std::env::var("NV_LIVE_YOUTUBE").is_err() {
        return eprintln!("skipped: NV_LIVE_YOUTUBE not set");
    }
    use nv::youtube::*;
    let policy = HwPolicy::from_caps(&nv::profile::Capabilities::probe(), 480); // small, fast
    let r = resolve(&ResolveCache::default(), "HOfdboHvshg", &policy).unwrap_or_else(|e| panic!("{}", e.message()));
    let dir = std::env::temp_dir().join(format!("nv-ytdl-test-{}", std::process::id()));
    let mut last = 0.0f32;
    let path = nv::ytdownload::download("HOfdboHvshg", &r.choice, &r.info.title, &dir, |p| last = p, || false).expect("download");
    eprintln!("download: {} ({} bytes), last progress {last:.0}%", path.file_name().unwrap().to_string_lossy(), std::fs::metadata(&path).unwrap().len());
    assert!(path.extension().is_some_and(|e| e == "mp4"));
    let probe = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"]).arg(&path).output().unwrap();
    let streams = String::from_utf8_lossy(&probe.stdout).to_string();
    assert!(streams.contains("video") && streams.contains("audio"), "expected both streams, got {streams:?}");
    assert!(last > 50.0, "progress was reported: {last}");
    let _ = std::fs::remove_dir_all(dir);
}

/// REAL ACCOUNT, READ-ONLY, COUNTS ONLY. Opt in with NV_LIVE_YT_SYNC=1 (needs Firefox signed in to YouTube).
/// Runs the one-time import and checks only properties and counts; names and ids are never printed.
#[test]
fn real_account_sync_imports_valid_channels_and_stores_no_cookies() {
    if std::env::var("NV_LIVE_YT_SYNC").is_err() {
        return eprintln!("skipped: NV_LIVE_YT_SYNC not set");
    }
    use nv::ytaccount::*;
    let profiles = firefox_profiles();
    let p = pick_profile(&profiles).expect("a Firefox profile with cookies");
    let a = sync_once(p, chrono::Utc::now().timestamp()).unwrap_or_else(|e| panic!("{}", e.message()));
    eprintln!("sync: channels={} watched_history={}", a.channels.len(), a.watched.len());
    assert!(!a.channels.is_empty());
    assert!(a.channels.iter().all(|c| c.id.starts_with("UC") && c.id.len() >= 22), "valid channel ids");
    let tmp = std::env::temp_dir().join(format!("nv-sync-check-{}.json", std::process::id()));
    save(&tmp, &a).unwrap();
    let text = std::fs::read_to_string(&tmp).unwrap().to_lowercase();
    assert!(!["cookie", "sapisid", "token"].iter().any(|w| text.contains(w)), "stored data must not mention cookies");
    let _ = std::fs::remove_file(tmp);
}

/// PUTS A REAL VIDEO ON REAL TVs through their own YouTube apps. Opt in with NV_LIVE_YT_CAST="Name1,Name2".
/// Plays a short Creative-Commons trailer, pauses, seeks, resumes, then stops (closing the TV's YouTube app).
#[test]
fn native_youtube_casting_works_on_real_tvs() {
    let Ok(names) = std::env::var("NV_LIVE_YT_CAST") else { return eprintln!("skipped: NV_LIVE_YT_CAST not set") };
    use mde_media_core::cast::{mdns, youtube};
    use nv::castctl::CastControl;
    use std::time::{Duration, Instant};
    for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let wait = |l: &dyn CastControl, want: &str, secs: u64| {
            let end = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < end {
                if l.state().player_state == want { return true; }
                std::thread::sleep(Duration::from_millis(300));
            }
            false
        };
        // Fresh address by name, never a remembered IP.
        let dev = mdns::resolve_chromecast(name, Duration::from_secs(6)).unwrap_or_else(|| panic!("no TV named {name:?} answered mDNS"));
        let host = dev.addr.to_string();
        let screen = youtube::launch_and_get_screen_id(&host).unwrap_or_else(|e| panic!("{name}: could not launch YouTube: {e:#}"));
        // Whatever happens below, close the TV's YouTube app so no TV is left playing.
        struct CloseApp(String);
        impl Drop for CloseApp {
            fn drop(&mut self) {
                let _ = mde_media_core::cast::youtube::stop_app(&self.0);
            }
        }
        let _close = CloseApp(host.clone());
        let l = nv::ytlounge::Lounge::connect(name, &host, &screen).unwrap_or_else(|e| panic!("{name}: could not pair: {e:#}"));
        l.play_video("HOfdboHvshg", 0.0).unwrap_or_else(|e| panic!("{name}: could not start the video: {e:#}"));
        assert!(wait(&l, "PLAYING", 30), "{name}: never started playing: {:?}", l.state());
        let st = l.state();
        eprintln!("{name}: PLAYING, duration {:?}", st.duration);
        assert!(st.duration.is_some_and(|d| (d - 52.0).abs() < 2.0), "{name}: wrong video? {:?}", st.duration);
        std::thread::sleep(Duration::from_secs(3));
        l.pause();
        assert!(wait(&l, "PAUSED", 10), "{name}: pause did not take: {:?}", l.state());
        eprintln!("{name}: PAUSED at {:.1}s", l.state().current_time);
        l.seek(30.0);
        l.play();
        assert!(wait(&l, "PLAYING", 12), "{name}: did not resume after seek: {:?}", l.state());
        std::thread::sleep(Duration::from_secs(3));
        let t = l.state().current_time;
        eprintln!("{name}: resumed, now at {t:.1}s");
        assert!(t >= 28.0, "{name}: seek to 30 s did not land: {t}");
        Box::new(l).stop();
        eprintln!("{name}: stopped; its YouTube app was closed");
    }
}

/// READ-ONLY: the server's public user list and this user's restrictions (counts and flags only).
#[test]
fn public_users_and_restrictions_are_readable() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let base = std::env::var("NV_LIVE_JELLYFIN").unwrap();
    let users = nv::profiles::fetch_public_users(&base).expect("public users");
    let me = be.client().get(&format!("/Users/{}", be.client().user_id())).unwrap();
    let r = nv::profiles::Restrictions::from_policy(&me["Policy"]);
    eprintln!("profiles: {} public user(s); this user: admin={} restricted={}", users.len(), r.is_admin, r.is_restricted());
    assert!(r.is_admin, "the test account is the server's administrator");
    done(be);
}

/// READ-ONLY: every filter the library page offers must actually restrict the real server's results.
#[test]
fn library_filters_really_filter() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let libs = be.libraries().unwrap();
    let movies = libs.iter().find(|l| l.collection_type == "movies").unwrap();
    let base = ItemQuery { parent_id: Some(movies.id.clone()), kinds: vec![ItemKind::Movie], limit: 40, ..Default::default() };
    let all = be.items(&base).unwrap();
    assert!(all.total > 100, "a real library");

    // genre: every result carries the genre
    let genres = be.genres(Some(&movies.id)).unwrap();
    assert!(genres.len() > 3, "genres listed: {}", genres.len());
    let g = genres.iter().find(|g| g.as_str() == "Science Fiction").or(genres.first()).unwrap().clone();
    let by_genre = be.items(&ItemQuery { genres: vec![g.clone()], ..base.clone() }).unwrap();
    assert!(by_genre.total > 0 && by_genre.total < all.total, "the genre narrows the library");
    assert!(by_genre.items.iter().all(|i| i.genres.iter().any(|x| x == &g)), "every result is {g}");

    // sort by year descending is monotonic
    let newest = be.items(&ItemQuery { sort_by: Some("ProductionYear,SortName".into()), descending: true, ..base.clone() }).unwrap();
    let years: Vec<i32> = newest.items.iter().filter_map(|i| i.year).collect();
    assert!(years.windows(2).all(|w| w[0] >= w[1]), "newest first: {years:?}");

    // minimum rating
    let good = be.items(&ItemQuery { min_community_rating: Some(8.0), ..base.clone() }).unwrap();
    assert!(good.total < all.total);
    assert!(good.items.iter().all(|i| i.community_rating.unwrap_or(0.0) >= 8.0), "every result is 8+");

    // watched state: unwatched and watched are disjoint and add up
    let unplayed = be.items(&ItemQuery { unplayed_only: true, ..base.clone() }).unwrap();
    let played = be.items(&ItemQuery { played_only: true, ..base.clone() }).unwrap();
    assert!(unplayed.items.iter().all(|i| !i.played) && played.items.iter().all(|i| i.played));
    assert_eq!(unplayed.total + played.total, all.total, "watched + unwatched = everything");

    // paging: the second page continues where the first stopped, with no overlap
    let p1 = be.items(&ItemQuery { limit: 30, ..base.clone() }).unwrap();
    let p2 = be.items(&ItemQuery { limit: 30, start: 30, ..base.clone() }).unwrap();
    assert!(p1.items.iter().all(|a| p2.items.iter().all(|b| a.id != b.id)), "pages do not overlap");

    // a person's page: pick someone from a detail record, then everything returned involves them
    let detail = be.item(&all.items[0].id).unwrap();
    if let Some(actor) = detail.people.iter().find(|p| p.kind == "Actor") {
        let films = be.items(&ItemQuery { person_id: Some(actor.id.clone()), kinds: vec![ItemKind::Movie], ..Default::default() }).unwrap();
        assert!(films.total >= 1 && films.items.iter().any(|f| f.id == detail.id), "the person's filmography includes this film");
        eprintln!("library: person page returned {} title(s)", films.total);
    }
    eprintln!("library: {} movies; genre {:?} -> {}; 8+ -> {}; unwatched {} + watched {}", all.total, g, by_genre.total, good.total, unplayed.total, played.total);
    done(be);
}

/// READ-ONLY on the server (a GET of the original file); writes only into a temp folder. Downloads the
/// smallest short title, interrupts it, resumes it, and checks the finished file is byte-exact.
#[test]
fn download_interrupt_resume_and_list_offline() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let c = be.client();
    let v = c.get(&format!("/Users/{}/Items?Recursive=true&IncludeItemTypes=Movie&SortBy=Runtime&SortOrder=Ascending&Limit=30&Fields=MediaSources,Overview", c.user_id())).unwrap();
    let pick = v["Items"].as_array().unwrap().iter().find(|i| i["RunTimeTicks"].as_i64().unwrap_or(0) > 0 && i["MediaSources"][0]["Size"].as_u64().unwrap_or(u64::MAX) < 400_000_000).expect("a small title");
    let id = pick["Id"].as_str().unwrap().to_string();
    let size = pick["MediaSources"][0]["Size"].as_u64().unwrap();
    let item = be.item(&id).unwrap();
    // NV_LIVE_KEEP_DIR keeps the result in a folder of your choice (for looking at it in the app).
    let keep = std::env::var("NV_LIVE_KEEP_DIR").ok();
    let tmp = tempfile::tempdir().unwrap();
    let dir_path = keep.as_deref().map(std::path::Path::new).unwrap_or(tmp.path());
    struct P<'a>(&'a std::path::Path);
    impl<'a> P<'a> { fn path(&self) -> &std::path::Path { self.0 } }
    let dir = P(dir_path);
    nv::offline::save_meta(dir.path(), &item).unwrap();
    let dest = nv::offline::media_path(dir.path(), &id, item.media.container.as_deref());
    let url = format!("{}/Items/{}/Download?api_key={}", c.base(), id, c.token());
    // 1) interrupt after ~2 MB
    let stop = AtomicBool::new(false);
    let first = nv::downloads::fetch_resumable(&url, &dest, |got, _| if got > 2_000_000 { stop.store(true, Ordering::Relaxed) }, || stop.load(Ordering::Relaxed)).unwrap();
    let got = match first { nv::downloads::Fetch::Cancelled { bytes } => bytes, other => panic!("expected an interruption, got {other:?}") };
    assert!(got > 0 && got < size && dest.with_extension("part").exists());
    assert!(nv::offline::scan(dir.path()).is_empty(), "half a file is not listed");
    // 2) resume to the end
    let finished = nv::downloads::fetch_resumable(&url, &dest, |_, _| {}, || false).unwrap();
    assert_eq!(finished, nv::downloads::Fetch::Done { bytes: size }, "byte-exact size after resuming");
    assert_eq!(std::fs::metadata(&dest).unwrap().len(), size);
    let listed = nv::offline::scan(dir.path());
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].item.id, id);
    assert!(nv::offline::plan_for(&listed[0]).url.starts_with("file://"));
    eprintln!("download: {} MB, interrupted at {} KB, resumed to the exact size", size / 1_000_000, got / 1000);
    done(be);
}

/// READ-ONLY: find DLNA media servers on the LAN and browse the top level of each (Browse calls only).
#[test]
fn dlna_servers_are_found_and_browsable() {
    use std::io::Read;
    if std::env::var("NV_LIVE_DLNA").is_err() {
        return eprintln!("skipped: NV_LIVE_DLNA not set");
    }
    let servers = nv::dlna::discover(std::time::Duration::from_secs(4));
    assert!(!servers.is_empty(), "no DLNA media servers answered");
    for s in &servers {
        let (top, total) = nv::dlna::browse(s, "0", 0, 50).unwrap_or_else(|e| panic!("{}: {e:#}", s.name));
        eprintln!("dlna: {:?} -> {} top-level entries ({} total), {} folders", s.name, top.len(), total, top.iter().filter(|e| e.is_container).count());
        assert!(total as usize >= top.len() && !top.is_empty());
        // walk down (breadth-first, at most 40 Browse calls) to a real video and prove its URL answers a range request
        let mut queue = std::collections::VecDeque::from(vec![("0".to_string(), 0)]);
        let (mut calls, mut found) = (0, None);
        while let Some((oid, depth)) = queue.pop_front() {
            if calls >= 40 || found.is_some() { break; }
            calls += 1;
            let Ok((kids, _)) = nv::dlna::browse(s, &oid, 0, 60) else { continue };
            if let Some(v) = kids.iter().find(|k| k.is_video() && k.url.is_some()) { found = Some(v.clone()); break; }
            if depth < 4 { for k in kids.iter().filter(|k| k.is_container) { queue.push_back((k.id.clone(), depth + 1)); } }
        }
        match found {
            Some(v) => {
                let r = ureq::get(v.url.as_ref().unwrap()).set("Range", "bytes=0-1023").call().expect("range request");
                let mut got = Vec::new();
                std::io::Read::read_to_end(&mut r.into_reader().take(1024), &mut got).unwrap();
                eprintln!("dlna:   video {:?} ({:?}, {:?} s) answered a range request with {} bytes", v.title, v.mime, v.duration_secs, got.len());
                assert!(got.len() > 0);
            }
            None => eprintln!("dlna:   no video found within 40 Browse calls on {:?}", s.name),
        }
        // go one level down into the first folder
        if let Some(f) = top.iter().find(|e| e.is_container) {
            let (kids, n) = nv::dlna::browse(s, &f.id, 0, 20).unwrap();
            eprintln!("dlna:   folder {:?}: {} children, {} total, {} videos with urls", f.title, kids.len(), n, kids.iter().filter(|k| k.is_video() && k.url.is_some()).count());
        }
    }
}

/// READ-ONLY: the server's subtitle provider returns ranked results for a real title (search only; the
/// save step writes to the server and is not exercised here).
#[test]
fn online_subtitle_search_returns_ranked_results() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let c = be.client();
    let v = c.get(&format!("/Users/{}/Items?Recursive=true&IncludeItemTypes=Movie&Limit=1&SortBy=Random", c.user_id())).unwrap();
    let id = v["Items"][0]["Id"].as_str().unwrap();
    let raw = c.get(&nv::subsearch::search_path(id, "en")).unwrap();
    let ranked = nv::subsearch::rank(nv::subsearch::parse_results(&raw));
    eprintln!("subsearch: {} results; best: {:?} (hash match {}, rating {})", ranked.len(), ranked.first().map(|r| r.name.chars().take(50).collect::<String>()), ranked.first().map(|r| r.hash_match).unwrap_or(false), ranked.first().map(|r| r.rating).unwrap_or(0.0));
    assert!(!ranked.is_empty());
    let first_forced = ranked.iter().position(|r| r.forced);
    assert!(first_forced.map(|f| ranked[..f].iter().all(|r| !r.forced)).unwrap_or(true), "forced-only tracks never lead");
    done(be);
}

/// READ-ONLY: the DVR calls answer on a server that has Live TV enabled (no tuner here, so empty lists).
#[test]
fn dvr_lists_answer() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let timers = nv::dvr::timers(be.client()).expect("timers");
    let recs = nv::dvr::recordings(be.client()).expect("recordings");
    eprintln!("dvr: {} scheduled, {} recorded", timers.len(), recs.len());
    done(be);
}

/// Session-only writes (a throwaway login). Opens the real socket with the app's own `ws` client, declares
/// the session controllable, checks another login can see and command it, and reads the (empty) group
/// list. Never creates or joins a SyncPlay group.
#[test]
fn the_app_socket_receives_remote_commands_and_syncplay_lists() {
    let Some(be) = signed_in() else { return eprintln!("skipped: NV_LIVE_* not set") };
    let base = std::env::var("NV_LIVE_JELLYFIN").unwrap();
    let user = std::env::var("NV_LIVE_USER").unwrap();
    let pass = std::fs::read_to_string(std::env::var("NV_LIVE_PASS_FILE").unwrap()).unwrap();
    let mut me = Client::new(&base, ClientInfo::new("NV-SocketTest", "nv-socket-test"));
    me.authenticate_by_name(&user, pass.trim_end_matches(['\n', '\r'])).unwrap();
    let rx = nv::ws::connect(me.base(), me.token(), "nv-socket-test").expect("socket");
    me.post_json("/Sessions/Capabilities/Full", serde_json::json!({"PlayableMediaTypes": ["Video"], "SupportedCommands": [], "SupportsMediaControl": true})).unwrap();

    let remotes = nv::sessions::list(be.client(), "nv-live-test").unwrap();
    let mine = remotes.iter().find(|r| r.client_name == "NV-SocketTest").unwrap_or_else(|| panic!("not listed as a cast target: {remotes:?}"));
    nv::sessions::command(be.client(), &mine.session_id, "Pause", None).unwrap();
    nv::sessions::command(be.client(), &mine.session_id, "Seek", Some(42.0)).unwrap();
    let mut actions = Vec::new();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < end && actions.len() < 2 {
        if let Ok(m) = rx.recv_timeout(std::time::Duration::from_millis(300)) {
            if let Some(a) = nv::syncplay::route(&m) { actions.push(a); }
        }
    }
    eprintln!("socket: the app routed {actions:?}");
    assert_eq!(actions, vec![nv::syncplay::Action::Pause, nv::syncplay::Action::Seek(42.0)]);
    let groups = nv::syncplay::list(&me).unwrap();
    eprintln!("socket: {} SyncPlay group(s) on the server", groups.len());
    me.logout().unwrap();
    done(be);
}
