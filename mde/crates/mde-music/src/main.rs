use anyhow::Result;
use nm::{ui, ytm};

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
    mde_media_core::ytdlp::set_local_dir(ytm::repair_dir());
    ui::run_app()
}
