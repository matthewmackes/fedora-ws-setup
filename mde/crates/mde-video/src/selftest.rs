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

    check("remote input", (|| {
        let text = std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default();
        let devs = crate::ir::remote_devices(&text);
        Ok(if devs.is_empty() { "no remote or gamepad attached (the app works with keyboard and mouse)".to_string() } else { format!("{} device(s): {} (try --remote-test)", devs.len(), devs.join(", ")) })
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

/// `neighbourhood-video --remote-test [seconds]`: show what each remote or gamepad press does, as the app sees it.
/// Prints the device list, then one line per press: the key code and the Lean Back action it becomes (or "unmapped").
/// Returns the process exit code.
pub fn remote_test(secs: u64) -> i32 {
    use crate::lb::input::{load_keymap, remap_path, InputHub, EV_KEY};
    let text = std::fs::read_to_string("/proc/bus/input/devices").unwrap_or_default();
    let devs = crate::ir::remote_devices(&text);
    println!("remote-like devices: {}", if devs.is_empty() { "none found".to_string() } else { devs.join(", ") });
    let (tx, rx) = std::sync::mpsc::channel();
    let n = crate::ir::start_raw(tx);
    if n == 0 {
        println!("no device could be opened (is a remote attached, and are you in the `input` group?)");
        return 1;
    }
    println!("listening for {secs} s on {n} device(s): press buttons on the remote");
    let (keymap, _) = load_keymap(&remap_path()); // the same remap file the app reads
    let mut hub = InputHub::new(keymap);
    let t0 = std::time::Instant::now();
    let mut presses = 0;
    while t0.elapsed().as_secs() < secs {
        let Ok(r) = rx.recv_timeout(std::time::Duration::from_millis(200)) else { continue };
        let now = t0.elapsed().as_millis() as u64;
        if r.ev.ty == EV_KEY && r.ev.value == 1 {
            presses += 1;
            let acts = hub.raw(r, now);
            let what = if !acts.is_empty() {
                acts.iter().map(|a| a.name()).collect::<Vec<_>>().join(", ")
            } else if matches!(r.ev.code, 28 | 352 | 353) {
                "Ok (acts when released)".to_string() // OK waits for the release to tell a short press from a long one
            } else if matches!(r.ev.code, 29 | 97 | 42 | 54) {
                "(modifier: Ctrl or Shift, part of a combination)".to_string()
            } else {
                "UNMAPPED (add it to keymap.json)".to_string()
            };
            println!("press code {:>3} -> {}", r.ev.code, what);
        } else {
            let _ = hub.raw(r, now); // releases and modifiers keep the hub's state right
        }
    }
    println!("{presses} press(es) seen");
    0
}
