//! W730: the GStreamer pipeline. UI-free: the app passes in the video sink
//! (`gtk4paintablesink`), tests pass fakesinks.

use anyhow::{Context, Result};
use gst::prelude::*;
use gstreamer as gst;

#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    Eos,
    Error(String),
    /// 0–100; `< 100` means stalled/buffering.
    Buffering(i32),
    State(PlayState),
    /// Audio/subtitle track list may have changed.
    StreamsChanged,
    DurationChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayState {
    Stopped,
    Paused,
    Playing,
}

/// playbin `flags`: video | audio | text | soft-volume (| native-video off so the sink gets frames).
const FLAGS: u32 = 0x1 | 0x2 | 0x4 | 0x10;

pub struct Player {
    playbin: gst::Element,
    dynamics: Option<gst::Element>,
    buffering: std::sync::atomic::AtomicBool,
    /// Live stream: never pause to refill the buffer (a live source never reports 100%).
    live: std::sync::atomic::AtomicBool,
}

/// Linear threshold/ratio for "night mode" (audiodynamic compressor).
const NIGHT_THRESHOLD: f32 = 0.12;
const NIGHT_RATIO: f32 = 0.25;

/// Make hardware decoders (VA-API, NVDEC) win over software ones in decodebin.
/// If one fails to start, decodebin falls back to the next candidate as usual.
/// Returns the factory names that were raised.
pub fn prefer_hw_decoders() -> Vec<String> {
    let mut raised = Vec::new();
    if gst::init().is_err() {
        return raised;
    }
    for f in gst::ElementFactory::factories_with_type(gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO, gst::Rank::NONE) {
        let name = f.name().to_string();
        let hw = (name.starts_with("va") && name.ends_with("dec")) || (name.starts_with("nv") && name.ends_with("dec"));
        if hw && f.rank() < gst::Rank::PRIMARY + 10 {
            f.set_rank(gst::Rank::PRIMARY + 10);
            raised.push(name);
        }
    }
    raised
}

impl Player {
    /// `video_sink`/`audio_sink` of `None` use the system defaults.
    pub fn new(video_sink: Option<gst::Element>, audio_sink: Option<gst::Element>) -> Result<Self> {
        gst::init().context("gstreamer init")?;
        prefer_hw_decoders();
        let playbin = gst::ElementFactory::make("playbin").name("nv-playbin").build().context("create playbin (gst-plugins-base)")?;
        playbin.set_property_from_value("flags", &glib_flags(&playbin, FLAGS));
        if let Some(v) = video_sink {
            playbin.set_property("video-sink", &v);
        }
        if let Some(a) = audio_sink {
            playbin.set_property("audio-sink", &a);
        }
        let dynamics = Self::build_audio_filter(&playbin);
        Ok(Self { playbin, dynamics, buffering: Default::default(), live: Default::default() })
    }

    /// Fake sinks: no window, no sound. For tests and headless benchmarking.
    pub fn headless() -> Result<Self> {
        gst::init()?;
        let v = gst::ElementFactory::make("fakesink").property("sync", true).build()?;
        let a = gst::ElementFactory::make("fakesink").property("sync", true).build()?;
        Self::new(Some(v), Some(a))
    }

    /// `audioconvert ! nmeq ! audiodynamic ! audioconvert`. The EQ is the shared Music `nmeq`;
    /// the compressor is a pass-through until night mode is switched on.
    fn build_audio_filter(playbin: &gst::Element) -> Option<gst::Element> {
        mde_media_core::eq::ensure_registered();
        let mk = |name: &str| gst::ElementFactory::make(name).build().ok();
        let (c1, eq, dynamics, c2) = (mk("audioconvert")?, mk("nmeq"), mk("audiodynamic")?, mk("audioconvert")?);
        let bin = gst::Bin::with_name("nv-audio-filter");
        let mut chain = vec![c1];
        chain.extend(eq);
        chain.push(dynamics.clone());
        chain.push(c2);
        bin.add_many(&chain).ok()?;
        gst::Element::link_many(&chain).ok()?;
        let sink = gst::GhostPad::with_target(&chain.first()?.static_pad("sink")?).ok()?;
        let src = gst::GhostPad::with_target(&chain.last()?.static_pad("src")?).ok()?;
        bin.add_pad(&sink).ok()?;
        bin.add_pad(&src).ok()?;
        playbin.set_property("audio-filter", &bin);
        dynamics.set_property_from_str("mode", "compressor");
        let p = Self { playbin: playbin.clone(), dynamics: Some(dynamics.clone()), buffering: Default::default(), live: Default::default() };
        p.set_night_mode(false);
        Some(dynamics)
    }

    pub fn bus(&self) -> gst::Bus {
        self.playbin.bus().expect("playbin has a bus")
    }

    /// Mark the next stream as live (HLS channels): buffering messages then never pause playback.
    pub fn set_live(&self, live: bool) {
        self.live.store(live, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn is_live(&self) -> bool {
        self.live.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_uri(&self, uri: &str) {
        let _ = self.playbin.set_state(gst::State::Null);
        self.playbin.set_property("uri", uri);
    }

    /// Add an external subtitle file/URL (must be called before PLAYING).
    pub fn set_suburi(&self, uri: &str) {
        self.playbin.set_property("suburi", uri);
    }

    pub fn play(&self) -> Result<()> {
        self.playbin.set_state(gst::State::Playing).context("play")?;
        Ok(())
    }

    pub fn pause(&self) -> Result<()> {
        self.playbin.set_state(gst::State::Paused).context("pause")?;
        Ok(())
    }

    pub fn stop(&self) {
        let _ = self.playbin.set_state(gst::State::Null);
    }

    pub fn state(&self) -> PlayState {
        match self.playbin.current_state() {
            gst::State::Playing => PlayState::Playing,
            gst::State::Paused => PlayState::Paused,
            _ => PlayState::Stopped,
        }
    }

    pub fn position_secs(&self) -> f64 {
        self.playbin.query_position::<gst::ClockTime>().map(|t| t.nseconds() as f64 / 1e9).unwrap_or(0.0)
    }

    pub fn duration_secs(&self) -> Option<f64> {
        self.playbin.query_duration::<gst::ClockTime>().map(|t| t.nseconds() as f64 / 1e9)
    }

    /// Accurate seek (lands on the requested frame, not the previous keyframe).
    pub fn seek_secs(&self, secs: f64) -> Result<()> {
        let t = gst::ClockTime::from_nseconds((secs.max(0.0) * 1e9) as u64);
        self.playbin.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, t).context("seek")?;
        Ok(())
    }

    /// Change playback speed, pitch-corrected by `scaletempo` inside playbin.
    pub fn set_rate(&self, rate: f64) -> Result<()> {
        let pos = self.playbin.query_position::<gst::ClockTime>().unwrap_or(gst::ClockTime::ZERO);
        self.playbin
            .seek(rate, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::SeekType::Set, pos, gst::SeekType::None, gst::ClockTime::NONE)
            .context("set rate")?;
        Ok(())
    }

    pub fn set_volume(&self, v: f64) {
        self.playbin.set_property("volume", v.clamp(0.0, 2.0));
    }

    pub fn volume(&self) -> f64 {
        self.playbin.property::<f64>("volume")
    }

    pub fn set_mute(&self, m: bool) {
        self.playbin.set_property("mute", m);
    }

    pub fn is_muted(&self) -> bool {
        self.playbin.property::<bool>("mute")
    }

    /// Night mode: compress loud passages so dialogue stays audible at low volume.
    pub fn set_night_mode(&self, on: bool) {
        if let Some(d) = &self.dynamics {
            d.set_property("threshold", if on { NIGHT_THRESHOLD } else { 0.0f32 });
            d.set_property("ratio", if on { NIGHT_RATIO } else { 1.0f32 });
        }
    }

    pub fn night_mode(&self) -> bool {
        self.dynamics.as_ref().map(|d| d.property::<f32>("ratio") < 1.0).unwrap_or(false)
    }

    pub fn n_audio(&self) -> i32 {
        self.playbin.property::<i32>("n-audio")
    }

    pub fn n_text(&self) -> i32 {
        self.playbin.property::<i32>("n-text")
    }

    /// Index of the active subtitle stream, or `None` when subtitles are off.
    pub fn current_text_index(&self) -> Option<i32> {
        let flags = self.playbin.property_value("flags");
        let on = glib_flags_value(&flags).map(|f| f & 0x4 != 0).unwrap_or(true);
        let i = self.playbin.property::<i32>("current-text");
        (on && i >= 0).then_some(i)
    }

    pub fn current_audio(&self) -> i32 {
        self.playbin.property::<i32>("current-audio")
    }

    pub fn select_audio(&self, i: i32) {
        self.playbin.set_property("current-audio", i);
    }

    /// `None` turns subtitles off.
    pub fn select_text(&self, i: Option<i32>) {
        let flags = self.playbin.property_value("flags");
        let cur: u32 = flags.get::<u32>().ok().or_else(|| glib_flags_value(&flags)).unwrap_or(FLAGS);
        let want = if i.is_some() { cur | 0x4 } else { cur & !0x4 };
        self.playbin.set_property_from_value("flags", &glib_flags(&self.playbin, want));
        if let Some(i) = i {
            self.playbin.set_property("current-text", i);
        }
    }

    /// Names of the elements in the pipeline (for the stats overlay / HW-decode detection).
    pub fn element_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(bin) = self.playbin.downcast_ref::<gst::Bin>() {
            let mut it = bin.iterate_recurse();
            while let Ok(Some(e)) = it.next() {
                if let Some(f) = e.factory() {
                    out.push(f.name().to_string());
                }
            }
        }
        out
    }

    /// True when a hardware video decoder (VA-API, NVDEC, V4L2) is in the pipeline.
    pub fn hw_decode(&self) -> bool {
        self.element_names().iter().any(|n| (n.starts_with("va") && n.ends_with("dec")) || n.contains("vaapi") || n.starts_with("nv") && n.ends_with("dec") || n.starts_with("v4l2") && n.ends_with("dec"))
    }

    /// Drain pending bus messages into events (call from a timer).
    pub fn poll_events(&self) -> Vec<PlayerEvent> {
        let bus = self.bus();
        let mut out = Vec::new();
        while let Some(msg) = bus.pop() {
            use gst::MessageView as M;
            match msg.view() {
                M::Eos(_) => out.push(PlayerEvent::Eos),
                M::Error(e) => out.push(PlayerEvent::Error(format!("{} ({})", e.error(), e.debug().unwrap_or_default()))),
                M::Buffering(b) => {
                    let p = b.percent();
                    self.buffering.store(p < 100, std::sync::atomic::Ordering::Relaxed);
                    // Hold playback while the buffer refills, resume at 100%. Not for live streams.
                    if !self.is_live() && self.playbin.current_state() != gst::State::Null {
                        let _ = self.playbin.set_state(if p < 100 { gst::State::Paused } else { gst::State::Playing });
                    }
                    out.push(PlayerEvent::Buffering(p));
                }
                M::StateChanged(s) if msg.src().map(|x| x == self.playbin.upcast_ref::<gst::Object>()).unwrap_or(false) => {
                    out.push(PlayerEvent::State(match s.current() {
                        gst::State::Playing => PlayState::Playing,
                        gst::State::Paused => PlayState::Paused,
                        _ => PlayState::Stopped,
                    }));
                }
                M::StreamCollection(_) | M::StreamsSelected(_) => out.push(PlayerEvent::StreamsChanged),
                M::DurationChanged(_) => out.push(PlayerEvent::DurationChanged),
                _ => {}
            }
        }
        out
    }

    pub fn is_buffering(&self) -> bool {
        self.buffering.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.playbin.set_state(gst::State::Null);
    }
}

fn glib_flags(playbin: &gst::Element, bits: u32) -> glib::Value {
    let pspec = playbin.find_property("flags").expect("playbin flags");
    let class = glib::FlagsClass::with_type(pspec.value_type()).expect("flags class");
    class.to_value(bits).expect("flags value")
}

fn glib_flags_value(v: &glib::Value) -> Option<u32> {
    let (_, bits) = glib::FlagsValue::from_value(v)?;
    Some(bits.first().map(|f| f.value()).unwrap_or(0)).map(|_| {
        // sum the set flag bits
        glib::FlagsValue::from_value(v).map(|(_, f)| f.iter().fold(0u32, |a, x| a | x.value())).unwrap_or(0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// 3 s of colour bars + a 440 Hz tone, h264/aac in MP4.
    fn sample(dir: &std::path::Path) -> Option<std::path::PathBuf> {
        let p = dir.join("t.mp4");
        let ok = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=320x180:rate=25:duration=3", "-f", "lavfi", "-i", "sine=frequency=440:duration=3", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"])
            .arg(&p)
            .status()
            .ok()?
            .success();
        ok.then_some(p)
    }

    fn wait_for(p: &Player, mut pred: impl FnMut(&[PlayerEvent]) -> bool, secs: u64) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if pred(&p.poll_events()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        false
    }

    #[test]
    fn plays_to_eos_seeks_and_reports_position() {
        let d = tempfile::tempdir().unwrap();
        let Some(f) = sample(d.path()) else { return eprintln!("skipped: no ffmpeg") };
        let p = Player::headless().unwrap();
        p.set_uri(&format!("file://{}", f.display()));
        p.pause().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::State(PlayState::Paused)), 8), "reaches PAUSED");
        let dur = p.duration_secs().expect("duration");
        assert!((dur - 3.0).abs() < 0.3, "duration {dur}");
        p.seek_secs(1.5).unwrap();
        wait_for(&p, |_| false, 1);
        p.play().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::Eos), 10), "reaches EOS");
        assert!(p.position_secs() >= 2.5, "position after EOS: {}", p.position_secs());
    }

    #[test]
    fn volume_mute_and_night_mode_round_trip() {
        let p = Player::headless().unwrap();
        p.set_volume(0.4);
        assert!((p.volume() - 0.4).abs() < 1e-6);
        p.set_volume(9.0);
        assert!((p.volume() - 2.0).abs() < 1e-6, "clamped to 200%");
        p.set_mute(true);
        assert!(p.is_muted());
        assert!(!p.night_mode());
        p.set_night_mode(true);
        assert!(p.night_mode());
        p.set_night_mode(false);
        assert!(!p.night_mode());
    }

    #[test]
    fn live_flag_round_trips() {
        let p = Player::headless().unwrap();
        assert!(!p.is_live());
        p.set_live(true);
        assert!(p.is_live());
        p.set_live(false);
        assert!(!p.is_live());
    }

    #[test]
    fn subtitle_track_can_be_toggled_and_errors_surface() {
        let p = Player::headless().unwrap();
        p.select_text(None);
        p.select_text(Some(0));
        // A dead URL must produce an Error event, not a hang or panic.
        p.set_uri("file:///nonexistent/video.mkv");
        let _ = p.pause();
        assert!(wait_for(&p, |e| e.iter().any(|x| matches!(x, PlayerEvent::Error(_))), 8), "error event");
    }

    #[test]
    fn hardware_decoders_are_preferred_when_present() {
        let raised = prefer_hw_decoders();
        eprintln!("raised: {raised:?}");
        let d = tempfile::tempdir().unwrap();
        let Some(f) = sample(d.path()) else { return eprintln!("skipped: no ffmpeg") };
        if !raised.iter().any(|n| n == "vah264dec") {
            return eprintln!("skipped: no vah264dec on this machine");
        }
        let p = Player::headless().unwrap();
        p.set_uri(&format!("file://{}", f.display()));
        p.pause().unwrap();
        assert!(wait_for(&p, |e| e.iter().any(|x| matches!(x, PlayerEvent::State(PlayState::Paused) | PlayerEvent::Error(_))), 10));
        let names = p.element_names();
        eprintln!("pipeline: {names:?} hw={}", p.hw_decode());
        assert!(p.hw_decode(), "expected a VA decoder, got {names:?}");
        // and it still plays to the end
        p.play().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::Eos), 10));
    }

    #[test]
    fn element_list_is_inspectable() {
        let d = tempfile::tempdir().unwrap();
        let Some(f) = sample(d.path()) else { return eprintln!("skipped: no ffmpeg") };
        let p = Player::headless().unwrap();
        p.set_uri(&format!("file://{}", f.display()));
        p.pause().unwrap();
        wait_for(&p, |e| e.contains(&PlayerEvent::State(PlayState::Paused)), 8);
        let names = p.element_names();
        eprintln!("pipeline: {names:?} hw={}", p.hw_decode());
        assert!(names.iter().any(|n| n.contains("dec") || n.contains("h264")), "{names:?}");
    }
}
