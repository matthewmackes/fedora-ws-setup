//! LIVE Chromecast test: it puts a 15-second test pattern on a real TV. Opt-in only:
//!   NV_LIVE_CAST=<friendly name>   e.g. NV_LIVE_CAST=Basement
//! The device is found by name through mDNS at run time (its IP can change). The receiver app is
//! always stopped at the end, which returns the TV to its home screen.

use mde_media_core::cast::chromecast::{content_type_for, Session};
use mde_media_core::cast::{mdns, serve::FileServer};
use std::process::Command;
use std::time::{Duration, Instant};

fn wait_for(s: &Session, want: &str, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if s.state().player_state == want {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    false
}

#[test]
fn cast_a_test_pattern_and_control_it() {
    let Ok(name) = std::env::var("NV_LIVE_CAST") else { return eprintln!("skipped: NV_LIVE_CAST not set") };
    let dev = mdns::resolve_chromecast(&name, Duration::from_secs(6)).unwrap_or_else(|| panic!("no Chromecast named {name:?} answered mDNS"));
    eprintln!("cast: found {:?} port {} (resolved just now)", dev.name, dev.port);

    // 15 s of colour bars and a counter, plus a quiet 440 Hz tone. No real content.
    let dir = std::env::temp_dir().join(format!("nv-cast-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let clip = dir.join("test-pattern.mp4");
    let ok = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=15", "-f", "lavfi", "-i", "sine=frequency=440:duration=15", "-af", "volume=0.08",
            "-c:v", "libx264", "-pix_fmt", "yuv420p", "-profile:v", "high", "-level", "4.0", "-c:a", "aac", "-b:a", "96k", "-movflags", "+faststart", "-shortest"])
        .arg(&clip)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg could not make the test clip");

    let server = FileServer::start(&clip, dev.addr).expect("file server");
    eprintln!("cast: serving the clip on this machine's LAN address");
    let session = Session::start(&dev.addr.to_string(), &server.url, content_type_for(&server.url), "Neighbourhood Video test pattern", 0.0).expect("start the cast");

    assert!(wait_for(&session, "PLAYING", 20), "never reached PLAYING: {:?}", session.state());
    eprintln!("cast: PLAYING, duration {:?}", session.state().duration);
    assert!(server.requests.load(std::sync::atomic::Ordering::Relaxed) > 0, "the TV never fetched the clip");

    std::thread::sleep(Duration::from_secs(3));
    let t1 = session.state().current_time;
    session.pause();
    assert!(wait_for(&session, "PAUSED", 8), "pause did not take: {:?}", session.state());
    let frozen = session.state().current_time;
    std::thread::sleep(Duration::from_secs(2));
    assert!((session.state().current_time - frozen).abs() < 0.6, "position moved while paused");
    eprintln!("cast: PAUSED at {frozen:.1}s (was {t1:.1}s)");

    session.seek(9.0);
    session.play();
    assert!(wait_for(&session, "PLAYING", 10));
    std::thread::sleep(Duration::from_secs(2));
    let after = session.state().current_time;
    assert!(after >= 8.0, "seek to 9 s did not land: {after}");
    eprintln!("cast: seeked, now at {after:.1}s");

    session.stop();
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!("cast: stopped; the receiver app was closed");
}
