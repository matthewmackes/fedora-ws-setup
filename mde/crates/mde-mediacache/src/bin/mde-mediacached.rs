//! The media cache service: `org.mde.MediaCache` on the session bus, answering from the index under the cache root.
//! `mde-mediacached [--root DIR]` (default `/var/lib/mde-media`). Runs until stopped.

use mediacache::{api::Api, dbus, index::Index};
use std::path::PathBuf;

fn main() {
    let root = std::env::args().skip_while(|a| a != "--root").nth(1).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/var/lib/mde-media"));
    let index = match Index::open(&root.join("index.db")) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("mde-mediacached: cannot open the index under {}: {e}", root.display());
            std::process::exit(1);
        }
    };
    let _conn = match dbus::serve(Api::new(index, root.clone()), None) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("mde-mediacached: cannot own {} on the session bus: {e}", dbus::NAME);
            std::process::exit(1);
        }
    };
    eprintln!("mde-mediacached: serving {} from {}", dbus::NAME, root.display());
    loop {
        std::thread::park();
    }
}
