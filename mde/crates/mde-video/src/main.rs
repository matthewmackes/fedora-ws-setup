use nv::ui;

fn main() -> gtk4::glib::ExitCode {
    if std::env::args().any(|a| a == "--selftest") {
        mde_media_core::ytdlp::set_local_dir(nv::ytupkeep::local_dir());
        std::process::exit(nv::selftest::run());
    }
    // One write to the YouTube account, on purpose: `--yt-write like|unlike|subscribe|unsubscribe <video or channel id>` (W810).
    // Refused unless Settings > Apps > "YouTube likes and subscriptions" is on.
    if let Some(i) = std::env::args().position(|a| a == "--yt-write") {
        let (verb, id) = (std::env::args().nth(i + 1).unwrap_or_default(), std::env::args().nth(i + 2).unwrap_or_default());
        let outcome = (|| -> anyhow::Result<String> {
            let w = nv::ytwrite::Write::parse(&verb, &id)?;
            if !nv::ytwrite::enabled() {
                anyhow::bail!("switched off: turn on Settings > Apps > YouTube likes and subscriptions first");
            }
            let profiles = nv::ytaccount::firefox_profiles();
            let Some(p) = nv::ytaccount::pick_profile(&profiles) else { anyhow::bail!("Firefox's cookies were not found") };
            let cookies = nv::ytwrite::read_cookies(&p.path)?;
            let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
            nv::ytwrite::perform(&w, &cookies, &nv::ytwrite::Net, ts)
        })();
        match outcome {
            Ok(msg) => {
                println!("{msg}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
    }
    // One overnight pre-cache run of the most-watched channels (W1225); put it on a timer to make it nightly.
    if std::env::args().any(|a| a == "--precache-yt") {
        tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::new("warn")).init();
        mde_media_core::ytdlp::set_local_dir(nv::ytupkeep::local_dir());
        let dir = nv::settings::Settings::load().download_path().join("YouTube").join("Overnight");
        match nv::ytprecache::run(&dir, &nv::ytprecache::Limits::default()) {
            Ok(msg) => {
                println!("{msg}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("precache failed: {e:#}");
                std::process::exit(1);
            }
        }
    }
    // Fill the YouTube subscriptions from a Google Takeout export: a subscriptions.csv, or the .tgz / .zip that holds one.
    if let Some(i) = std::env::args().position(|a| a == "--import-takeout") {
        let Some(file) = std::env::args().nth(i + 1) else {
            eprintln!("usage: neighbourhood-video --import-takeout <subscriptions.csv | takeout.tgz | takeout.zip>");
            std::process::exit(2);
        };
        match nv::ytaccount::import_takeout_file(std::path::Path::new(&file), &nv::ytaccount::path()) {
            Ok(msg) => {
                println!("{msg}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("import failed: {e}");
                std::process::exit(1);
            }
        }
    }
    // Add one channel from a link, @handle, or UC… id (TV Settings → Apps).
    if let Some(i) = std::env::args().position(|a| a == "--add-youtube-channel") {
        let Some(input) = std::env::args().nth(i + 1) else {
            eprintln!("usage: neighbourhood-video --add-youtube-channel <@handle | channel URL | UC…>");
            std::process::exit(2);
        };
        match nv::ytaccount::add_channel_from_input(&input, &nv::ytaccount::path()) {
            Ok(msg) => {
                println!("{msg}");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("add channel failed: {e}");
                std::process::exit(1);
            }
        }
    }
    // Fill the YouTube feed now (what opening the YouTube tab does): fetch each imported channel's public RSS and cache it.
    if std::env::args().any(|a| a == "--refresh-youtube-feed") {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        match nv::ytfeed::refresh_cache(&nv::ytaccount::path(), &nv::ytfeed::cache_path(), now) {
            Ok(n) => {
                println!("YouTube feed cached: {n} recent video(s) from your subscriptions.");
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("feed refresh failed: {e}");
                std::process::exit(1);
            }
        }
    }
    if let Some(i) = std::env::args().position(|a| a == "--remote-test") {
        let secs = std::env::args().nth(i + 1).and_then(|s| s.parse().ok()).unwrap_or(60);
        std::process::exit(nv::selftest::remote_test(secs));
    }
    if std::env::args().any(|a| a == "--demo-zoom") {
        return ui::demo_zoom();
    }
    if std::env::args().any(|a| a == "--demo-wnynow") {
        return ui::demo_wnynow();
    }
    if std::env::args().any(|a| a == "--demo-cameras") {
        return ui::demo_cameras();
    }
    if std::env::args().any(|a| a == "--demo-guide") {
        return ui::demo_guide();
    }
    if std::env::args().any(|a| a == "--demo-buffering") {
        return ui::demo_buffering();
    }
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")))
        .init();
    // An app-managed yt-dlp (from the one-click update) is preferred over the system one.
    mde_media_core::ytdlp::set_local_dir(nv::ytupkeep::local_dir());
    ui::run()
}
