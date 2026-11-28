//! Does sound actually come out of the player's audio chain? Plays files through the real Player with a
//! metering fakesink and checks the peak. Files come from NV_AUDIO_FILES (comma separated).
use gstreamer as gst;
use gstreamer::prelude::*;
use gtk4::prelude::{GtkWindowExt, WidgetExt};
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
    if std::env::var("NV_LIVE").is_ok() { p.set_live(true); }
    p.set_uri(&(if file.contains("://") { file.to_string() } else { format!("file://{file}") }));
    p.play().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(std::env::var("NV_SECS").ok().and_then(|x| x.parse().ok()).unwrap_or(8)));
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
        for m in [Downmix::Off] {
            let (pk, _) = peak_of(f, m);
            eprintln!("{} {m:?}: peak {pk}", f.split('?').next().unwrap());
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

#[test]
#[ignore]
fn gtk_sink_plays() {
    gtk4::init().unwrap();
    gst::init().unwrap();
    gstgtk4::plugin_register_static().unwrap();
    let f = std::env::var("NV_AUDIO_FILES").unwrap();
    let sink = gst::ElementFactory::make("gtk4paintablesink").build().unwrap();
    let paintable = sink.property::<gtk4::gdk::Paintable>("paintable");
    let win = gtk4::Window::new();
    let pic = gtk4::Picture::new();
    pic.set_paintable(Some(&paintable));
    win.set_child(Some(&pic));
    win.set_default_size(960, 540);
    if std::env::var("NV_WINDOW").is_ok() { win.present(); }
    let p = Player::new(Some(sink), None).unwrap();
    p.set_uri(&(if f.contains("://") { f.clone() } else { format!("file://{f}") }));
    p.set_live(false);
    p.pause().unwrap();
    let ctx = gtk4::glib::MainContext::default();
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs() < 6 { while ctx.iteration(false) {} std::thread::sleep(std::time::Duration::from_millis(20)); }
    eprintln!("after pause: {:?} pos {}", p.state(), p.position_secs());
    for e in p.poll_events() { eprintln!("ev {:?}", e); }
    if let Ok(sec) = std::env::var("NV_SEEK") { p.seek_secs(sec.parse().unwrap()).unwrap(); }
    p.play().unwrap();
    let t1 = std::time::Instant::now();
    let secs: u64 = std::env::var("NV_SECS").ok().and_then(|x| x.parse().ok()).unwrap_or(5);
    let mut last = 0u64;
    let mut applied = false;
    while t1.elapsed().as_secs() < secs {
        while ctx.iteration(false) {}
        if !applied && std::env::var("NV_TRACKS").is_ok() && t1.elapsed().as_secs() >= 2 { applied = true; if std::env::var("NV_TRACKS").unwrap() != "text" { p.select_audio(0); } if std::env::var("NV_TRACKS").unwrap() != "audio" { p.select_text(None); } eprintln!("  applied default tracks"); }
        for e in p.poll_events() { eprintln!("  t={:.1} ev {:?}", t1.elapsed().as_secs_f32(), e); }
        if t1.elapsed().as_secs() / 2 != last { last = t1.elapsed().as_secs() / 2; eprintln!("  t={} pos {:.1} {:?} {:?}", t1.elapsed().as_secs(), p.position_secs(), p.state(), p.live_stats()); }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let bus = p.bus();
    while let Some(m) = bus.pop() { if let gst::MessageView::Error(e) = m.view() { eprintln!("ERR {} {:?}", e.error(), e.debug()); } }
    eprintln!("state {:?} pos {}", p.state(), p.position_secs());
    for e in p.element_names() { if e.starts_with("va") || e.starts_with("avdec") { eprint!("{e} "); } }
    eprintln!();
    p.stop();
}

#[test]
#[ignore]
fn pluto_live_stats() {
    gst::init().unwrap();
    let now = chrono::Utc::now().timestamp();
    let s = nv::pluto::start_session(now).unwrap();
    let ch = s.channels().unwrap().into_iter().find(|c| c.stitched).unwrap();
    let v = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    let a = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    let p = Player::new(Some(v), Some(a)).unwrap();
    p.set_live(true);
    p.set_uri(&s.stream_url(&ch.id));
    p.play().unwrap();
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs() < 40 {
        std::thread::sleep(std::time::Duration::from_secs(4));
        for e in p.poll_events() { if let nv::player::PlayerEvent::Error(m) = e { eprintln!("ERR {m}"); } }
        if let Some(bin) = p.pipeline_for_test().downcast_ref::<gst::Bin>() {
            let mut it = bin.iterate_recurse();
            while let Ok(Some(e)) = it.next() {
                let name = e.factory().map(|f| f.name().to_string()).unwrap_or_default();
                if name == "hlsdemux2" || name == "urisourcebin" || name == "decodebin3" {
                    let mut q = gst::query::Buffering::new(gst::Format::Time);
                    let ok = e.query(&mut q);
                    let mut sq = gst::query::Seeking::new(gst::Format::Time);
                    let ok2 = e.query(&mut sq);
                    let pos = e.query_position::<gst::ClockTime>();
                    let dur = e.query_duration::<gst::ClockTime>();
                    eprintln!("   {name}: buffering {ok} {:?} pct {:?} | seeking {ok2} {:?} | pos {:?} dur {:?}", q.ranges(), q.percent(), sq.result(), pos, dur);
                }
            }
        }
        eprintln!("t={} pos {:.1} stats {:?} {:?}", t0.elapsed().as_secs(), p.position_secs(), p.live_stats(), p.state());
    }
    p.stop();
}

#[test]
#[ignore]
fn pluto_soak() {
    gst::init().unwrap();
    let secs: u64 = std::env::var("NV_SECS").ok().and_then(|x| x.parse().ok()).unwrap_or(120);
    let now = chrono::Utc::now().timestamp();
    let s = nv::pluto::start_session(now).unwrap();
    let chs: Vec<_> = s.channels().unwrap().into_iter().filter(|c| c.stitched).collect();
    let ch = &chs[std::env::var("NV_CH").ok().and_then(|x| x.parse().ok()).unwrap_or(0)];
    eprintln!("channel {} #{}", ch.name, ch.number);
    let v = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    let a = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    let p = Player::new(Some(v), Some(a)).unwrap();
    p.set_live(true);
    p.set_uri(&s.stream_url(&ch.id));
    p.play().unwrap();
    let t0 = std::time::Instant::now();
    let mut h = nv::plutocache::Health::new(0);
    let mut last_stalls = 0;
    let mut next_print = 0;
    while t0.elapsed().as_secs() < secs {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let ms = t0.elapsed().as_millis() as u64;
        for e in p.poll_events() { match e { nv::player::PlayerEvent::Buffering(x) => eprintln!("  [{:.1}] buffering msg {x}%", ms as f32 / 1000.0), nv::player::PlayerEvent::Error(m) => eprintln!("  [{:.1}] ERROR {m}", ms as f32 / 1000.0), nv::player::PlayerEvent::Eos => eprintln!("  [{:.1}] EOS", ms as f32/1000.0), nv::player::PlayerEvent::State(st) => eprintln!("  [{:.1}] state {st:?}", ms as f32/1000.0), _ => {} } }
        let st = p.live_stats();
        h.sample(p.position_secs(), p.state() == nv::player::PlayState::Playing, st.ahead, st.to_live, st.bandwidth_bps, ms);
        if h.stalls > last_stalls { last_stalls = h.stalls; eprintln!("  [{:.1}] STALL #{} pos {:.1} {:?}", ms as f32 / 1000.0, h.stalls, p.position_secs(), st); }
        if ms / 10000 >= next_print { next_print += 1; eprintln!("[{:>4.0}s] pos {:.1} {}", ms as f32 / 1000.0, p.position_secs(), h.badge()); }
    }
    eprintln!("RESULT stalls={} stalled_ms={}", h.stalls, h.stalled_ms);
    p.stop();
}

#[test]
#[ignore]
fn pluto_dump_playlists() {
    let now = chrono::Utc::now().timestamp();
    let s = nv::pluto::start_session(now).unwrap();
    let ch = s.channels().unwrap().into_iter().find(|c| c.stitched).unwrap();
    let url = s.stream_url(&ch.id);
    let get = |u: &str| ureq::get(u).set("User-Agent", "Mozilla/5.0 NeighbourhoodVideo/2026").call().unwrap().into_string().unwrap();
    let mask = |t: &str| { let mut o = String::new(); for l in t.lines() { let l = if let Some(i) = l.find("jwt=") { format!("{}jwt=XXX", &l[..i]) } else { l.to_string() }; o.push_str(&l.chars().take(170).collect::<String>()); o.push('\n'); } o };
    let m = get(&url);
    eprintln!("MASTER\n{}", mask(&m));
    let base = url.rsplit_once('/').unwrap().0.to_string();
    let first = m.lines().find(|l| !l.starts_with('#') && !l.is_empty()).unwrap();
    let vu = if first.starts_with("http") { first.to_string() } else { format!("{base}/{first}") };
    let v = get(&vu);
    eprintln!("MEDIA segs={} total={}s", v.lines().filter(|l| l.starts_with("#EXTINF")).count(), v.lines().filter(|l| l.starts_with("#EXTINF")).map(|l| l[8..].trim_end_matches(',').split(',').next().unwrap().parse::<f64>().unwrap_or(0.0)).sum::<f64>());
    for l in v.lines().filter(|l| l.contains("EXT-X-KEY") || l.contains("EXT-X-MAP")) { eprintln!("KEYLINE {}", l.split("URI").next().unwrap()); }
    eprintln!("disc={} endlist={}", v.matches("DISCONTINUITY\n").count(), v.contains("ENDLIST"));
    let t0 = std::time::Instant::now();
    for _ in 0..4 { std::thread::sleep(std::time::Duration::from_secs(5)); let v2 = get(&vu); eprintln!("t={} seq={:?} segs={}", t0.elapsed().as_secs(), v2.lines().find(|l| l.starts_with("#EXT-X-MEDIA-SEQUENCE")), v2.lines().filter(|l| l.starts_with("#EXTINF")).count()); }
}

#[test]
#[ignore]
fn pluto_recorded_soak() {
    gst::init().unwrap();
    let secs: u64 = std::env::var("NV_SECS").ok().and_then(|x| x.parse().ok()).unwrap_or(70);
    let delay: u32 = std::env::var("NV_DELAY").ok().and_then(|x| x.parse().ok()).unwrap_or(25);
    let now = chrono::Utc::now().timestamp();
    let s = nv::pluto::start_session(now).unwrap();
    let ch = s.channels().unwrap().into_iter().find(|c| c.stitched).unwrap();
    let t_start = std::time::Instant::now();
    let rec = nv::timeshift::Recorder::start(&s.stream_url(&ch.id), nv::timeshift::Config { delay_secs: delay, ..Default::default() }).unwrap();
    eprintln!("recorder ready in {:?}: {:?}", t_start.elapsed(), rec.stats());
    let v = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    let a = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
    let p = Player::new(Some(v), Some(a)).unwrap();
    p.set_live(std::env::var("NV_LEGACY").is_err());
    p.set_uri(rec.url());
    p.play().unwrap();
    let t0 = std::time::Instant::now();
    let mut h = nv::plutocache::Health::new(0);
    let mut next = 0;
    while t0.elapsed().as_secs() < secs {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let ms = t0.elapsed().as_millis() as u64;
        for e in p.poll_events() { if let nv::player::PlayerEvent::Error(m) = e { eprintln!("  [{:.1}] ERROR {m}", ms as f32 / 1000.0); } }
        let st = p.live_stats();
        h.sample(p.position_secs(), p.state() == nv::player::PlayState::Playing, st.ahead, st.to_live, st.bandwidth_bps, ms);
        if ms / 10000 >= next { next += 1; let r = rec.stats(); eprintln!("[{:>3}s] pos {:.1} player {:?} | rec {:.0}s held {:.0}s segs {} fail {} gaps {} | behind live ~{:.0}s", ms / 1000, p.position_secs(), st, r.recorded_secs, r.held_back_secs, r.segments, r.upstream_fail, r.gaps, rec.behind_live_secs()); }
    }
    eprintln!("RESULT stalls={} stalled_ms={} {:?}", h.stalls, h.stalled_ms, rec.stats());
    p.stop();
}
