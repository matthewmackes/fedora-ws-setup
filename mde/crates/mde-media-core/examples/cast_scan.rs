//! Lists the cast devices visible on this network (read-only discovery): `cargo run -p mde-media-core --example cast_scan`.
fn main() {
    let devices = mde_media_core::cast::discover(std::time::Duration::from_secs(4));
    println!("{} device(s)", devices.len());
    for d in devices {
        println!("{} | {} | {} | {}", d.name, d.protocol.label(), d.address, d.control_url.unwrap_or_default());
    }
}
