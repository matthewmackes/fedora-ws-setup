//! Does sound actually come out of the player's audio chain? Plays files through the real Player with a
//! metering fakesink and checks the peak. Files come from NV_AUDIO_FILES (comma separated).
use gstreamer as gst;
use gstreamer::prelude::*;
use nv::player::Player;
use nv::settings::Downmix;
use std::sync::{atomic::{AtomicU32, Ordering}, Arc};

fn peak_of(file: &str, mode: Downmix) -> (f32, bool) {
    gst::init().unwrap();
    let a = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    let v = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    let peak = Arc::new(AtomicU32::new(0));
    let p2 = peak.clone();
    if std::env::var("NV_NOPROBE").is_err() { a.static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
        if let (Some(gst::PadProbeData::Buffer(b)), Some(caps)) = (&info.data, pad.current_caps()) {
            if p2.load(Ordering::Relaxed) == 0 { eprintln!("  buf {} {} bytes", caps, b.size()); }
            if caps.structure(0).and_then(|s| s.get::<&str>("format").ok()) == Some("F32LE") {
                if let Ok(m) = b.map_readable() {
                    for c in m.as_slice().chunks_exact(4) {
                        let x = f32::from_le_bytes([c[0], c[1], c[2], c[3]]).abs();
                        p2.fetch_max(x.to_bits(), Ordering::Relaxed);
                    }
                }
            }
        }
        gst::PadProbeReturn::Ok
    }); }
    let p = Player::new(Some(v), Some(a)).unwrap();
    p.set_downmix(mode);
    p.set_uri(&format!("file://{file}"));
    p.play().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(3));
    let bus = p.bus();
    while let Some(m) = bus.pop() {
        match m.view() {
            gst::MessageView::Error(e) => eprintln!("  BUS ERROR {} {:?}", e.error(), e.debug()),
            gst::MessageView::Warning(e) => eprintln!("  BUS WARN {} {:?}", e.error(), e.debug()),
            _ => {}
        }
    }
    eprintln!("  pos {} elems {:?}", p.position_secs(), p.element_names());
    let muted = p.is_muted();
    let vol = p.volume();
    eprintln!("  volume={vol} muted={muted}");
    p.stop();
    (f32::from_bits(peak.load(Ordering::Relaxed)), muted)
}

#[test]
#[ignore]
fn audio_has_signal() {
    let files = std::env::var("NV_AUDIO_FILES").expect("NV_AUDIO_FILES");
    for f in files.split(',') {
        for m in [Downmix::Off, Downmix::Standard, Downmix::DialogueForward] {
            let (pk, _) = peak_of(f, m);
            eprintln!("{f} {m:?}: peak {pk}");
            assert!(pk > 0.01, "silent: {f} {m:?}");
        }
    }
}

fn try_chain(file: &str, names: &[&str]) -> bool {
    gst::init().unwrap();
    mde_media_core::eq::ensure_registered();
    let pb = gst::ElementFactory::make("playbin").build().unwrap();
    pb.set_property("video-sink", gst::ElementFactory::make("fakesink").build().unwrap());
    pb.set_property("audio-sink", gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap());
    if std::env::var("NV_FLAGS").is_ok() { pb.set_property_from_str("flags", "video+audio+text+soft-volume"); }
    let bin = gst::Bin::new();
    let els: Vec<_> = names.iter().map(|n| gst::ElementFactory::make(n).build().unwrap()).collect();
    for e in &els { if e.factory().map(|f| f.name() == "audiodynamic").unwrap_or(false) {
        e.set_property_from_str("mode", "compressor");
        if std::env::var("NV_THR").is_ok() { e.set_property("threshold", 0.0f32); e.set_property("ratio", 1.0f32); }
    } }
    bin.add_many(&els).unwrap();
    gst::Element::link_many(&els).unwrap();
    bin.add_pad(&gst::GhostPad::with_target(&els[0].static_pad("sink").unwrap()).unwrap()).unwrap();
    bin.add_pad(&gst::GhostPad::with_target(&els.last().unwrap().static_pad("src").unwrap()).unwrap()).unwrap();
    pb.set_property("audio-filter", &bin);
    pb.set_property("uri", format!("file://{file}"));
    pb.set_state(gst::State::Playing).unwrap();
    std::thread::sleep(std::time::Duration::from_secs(2));
    let mut ok = true;
    while let Some(m) = pb.bus().unwrap().pop() {
        if let gst::MessageView::Error(e) = m.view() { eprintln!("  ERR {}", e.error()); ok = false; }
    }
    pb.set_state(gst::State::Null).unwrap();
    ok
}

#[test]
#[ignore]
fn bisect_chain() {
    let f = std::env::var("NV_AUDIO_FILES").unwrap();
    for chain in [vec!["audioconvert"], vec!["audioconvert", "capsfilter"], vec!["audioconvert", "capsfilter", "nmeq"], vec!["audioconvert", "capsfilter", "nmeq", "audiodynamic", "audioconvert"], vec!["audioconvert", "nmeq", "audioconvert"]] {
        eprintln!("{:?} => {}", chain, try_chain(&f, &chain));
    }
}

#[test]
#[ignore]
fn real_sink_stream() {
    gst::init().unwrap();
    let f = std::env::var("NV_AUDIO_FILES").unwrap();
    let v = gst::ElementFactory::make("fakesink").build().unwrap();
    let p = Player::new(Some(v), None).unwrap();
    p.set_uri(&format!("file://{f}"));
    p.play().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(2));
    let out = std::process::Command::new("wpctl").arg("status").output().unwrap();
    eprintln!("{}", String::from_utf8_lossy(&out.stdout).lines().skip_while(|l| !l.contains("Streams")).take(8).collect::<Vec<_>>().join("\n"));
    let bus = p.bus();
    while let Some(m) = bus.pop() { if let gst::MessageView::Error(e) = m.view() { eprintln!("ERR {} {:?}", e.error(), e.debug()); } }
    eprintln!("pos {}", p.position_secs());
    p.stop();
}
