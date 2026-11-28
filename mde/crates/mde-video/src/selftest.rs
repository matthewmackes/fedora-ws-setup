//! `neighbourhood-video --selftest`: headless checks that the pieces this app needs on this machine work
//! (GStreamer pipeline, capability probe and device profile, Network Neighbourhood places with fallback,
//! yt-dlp, the settings round trip). Prints one line per check and exits non-zero if any failed.

use crate::player::Player;
use crate::{places, profile, settings};

fn check(name: &str, r: Result<String, String>, failed: &mut u32) {
    match r {
        Ok(detail) => println!("PASS  {name}: {detail}"),
        Err(e) => {
            *failed += 1;
            println!("FAIL  {name}: {e}");
        }
    }
}

/// Returns the process exit code.
pub fn run() -> i32 {
    let mut failed = 0;

    check("pipeline", (|| {
        let p = Player::headless().map_err(|e| format!("{e:#}"))?;
        p.set_uri("audiotestsrc://");
        Ok(format!("headless player built ({} elements)", p.element_names().len()))
    })(), &mut failed);

    check("capability probe", (|| {
        let caps = profile::Capabilities::probe();
        let json = profile::device_profile(&caps, 0);
        let direct = json["DirectPlayProfiles"].as_array().map(|a| a.len()).unwrap_or(0);
        if direct == 0 {
            return Err("the device profile has no direct-play entries".into());
        }
        Ok(format!("{direct} direct-play profiles; hardware video decoders: {:?}", caps.video_hw))
    })(), &mut failed);

    check("places (D-Bus with file fallback)", (|| {
        let found = places::discover();
        Ok(format!("{} server(s) offered", found.len()))
    })(), &mut failed);

    check("yt-dlp", (|| {
        let out = mde_media_core::ytdlp::command().arg("--version").output().map_err(|e| format!("not runnable: {e}"))?;
        if !out.status.success() {
            return Err("yt-dlp exited with an error".into());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    })(), &mut failed);

    check("settings round trip", (|| {
        let dir = std::env::temp_dir().join(format!("nv-selftest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("settings.json");
        let mut s = settings::Settings::default();
        s.subtitle_style.size_pct = 140;
        std::fs::write(&path, serde_json::to_vec(&s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let back: settings::Settings = serde_json::from_slice(&std::fs::read(&path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        if back != s {
            return Err("settings changed on the way through disk".into());
        }
        Ok("saved and reloaded unchanged".into())
    })(), &mut failed);

    println!("{}", if failed == 0 { "selftest: all checks passed" } else { "selftest: FAILED" });
    failed.min(1) as i32
}
