use nv::ui;

fn main() -> gtk4::glib::ExitCode {
    if std::env::args().any(|a| a == "--selftest") {
        mde_media_core::ytdlp::set_local_dir(nv::ytupkeep::local_dir());
        std::process::exit(nv::selftest::run());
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
