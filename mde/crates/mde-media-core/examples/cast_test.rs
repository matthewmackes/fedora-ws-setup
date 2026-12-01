//! Casts a short, quiet generated tone to ONE named device, then stops it:
//! `cargo run -p mde-media-core --example cast_test -- "Basement" Chromecast`.
//! Only run with the device owner's go-ahead: it makes sound there for about 6 seconds.
use mde_media_core::cast::{self, serve::FileServer, CastProtocol};
use std::{net::IpAddr, time::Duration};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (name, proto) = (args.get(1).cloned().unwrap_or_default(), args.get(2).cloned().unwrap_or_default());
    let devices = cast::discover(Duration::from_secs(4));
    let Some(dev) = devices.into_iter().find(|d| d.name == name && d.protocol.label().eq_ignore_ascii_case(&proto)) else {
        eprintln!("no device {name} ({proto}) found");
        std::process::exit(2);
    };
    // 6 s of a 440 Hz sine at -30 dBFS, 44.1 kHz 16-bit mono WAV, so it is quiet at any receiver volume.
    let path = std::env::temp_dir().join("nm-cast-test-tone.wav");
    let (rate, secs) = (44100u32, 6u32);
    let n = rate * secs;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + n * 2).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((n * 2).to_le_bytes());
    for i in 0..n {
        let s = (i as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin() * 0.0316;
        wav.extend(((s * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(&path, wav).unwrap();
    let ip: IpAddr = dev.address.parse().expect("device address");
    let server = FileServer::start(&path, ip).expect("file server");
    println!("casting {} to {} ({})", server.url, dev.name, dev.protocol.label());
    if dev.protocol == CastProtocol::Chromecast || true {
        cast::cast_url(&dev, &server.url, "Neighbourhood Music test tone").expect("cast_url");
    }
    for _ in 0..8 {
        std::thread::sleep(Duration::from_secs(1));
        println!("requests served: {}", server.requests.load(std::sync::atomic::Ordering::Relaxed));
    }
    match cast::cast_stop(&dev) {
        Ok(()) => println!("stopped"),
        Err(e) => println!("stop: {e}"),
    }
}
