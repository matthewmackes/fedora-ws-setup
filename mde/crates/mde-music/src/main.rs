mod acquire;
mod artimg;
mod artwork;
mod backend;
mod cache;
mod control;
mod model;
mod offline;
mod mpris;
mod performer;
mod places;
mod player;
mod podcasts;
mod radio;
mod sync;
mod taste;
mod leanback;
mod ui;
mod unify;
mod urlfix;
mod ytm;

pub(crate) use mde_media_core::{cast, eq, history};

use anyhow::Result;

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
