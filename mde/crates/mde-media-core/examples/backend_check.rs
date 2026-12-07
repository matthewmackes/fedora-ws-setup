//! Read-only check of the Back End Stack from this box: the same health calls the Leanback Settings page makes.
//! `cargo run -p mde-media-core --example backend_check`. Reads ~/.config/mde/arr.json; writes and changes nothing.
use mde_media_core::arr::{config_path, Client, Config};

fn main() {
    let config = Config::load(&config_path());
    println!("config {} set up: {}", config_path().display(), config.is_set_up());
    let client = Client::new(config);
    match client.host_status() {
        Some(Ok(h)) => {
            for (k, v) in h.lines() {
                println!("  {k:<20} {v}");
            }
            for (key, _, text) in h.notices() {
                println!("  notice {key}: {text}");
            }
        }
        Some(Err(e)) => println!("  server status: {e:#}"),
        None => println!("  server status: no address"),
    }
    for h in client.all_health() {
        println!("  {:<10} {}", h.name, h.line());
    }
}
