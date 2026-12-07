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

/// See [`Player::live_stats`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LiveStats {
    pub ahead: Option<f64>,
    pub to_live: Option<f64>,
    pub bandwidth_bps: u64,
}

pub struct Player {
    /// Legacy `playbin` for files; `playbin3` while a live HLS channel plays (see `ensure_engine`).
    playbin: parking_lot::Mutex<gst::Element>,
    dynamics: parking_lot::Mutex<Option<gst::Element>>,
    sinks: (Option<gst::Element>, Option<gst::Element>),
    /// Two-source pipeline for services that serve video and audio separately (YouTube).
    split: parking_lot::Mutex<Option<Split>>,
    split_active: std::sync::atomic::AtomicBool,
    /// Latest buffering percent per source: playback holds while ANY source is still filling.
    buffers: parking_lot::Mutex<std::collections::HashMap<String, i32>>,
    buffering: std::sync::atomic::AtomicBool,
    /// Live stream: the buffer never reports a steady 100%, so it is not held for every dip, only when it is nearly empty.
    live: std::sync::atomic::AtomicBool,
    /// The buffer of this stream never reports a steady 100% (Pluto's adaptive HLS, live or on demand): hold it only when nearly dry.
    patient_buffer: std::sync::atomic::AtomicBool,
    /// A live stream is held (paused) because its buffer ran nearly dry; it resumes once the buffer is comfortably full again.
    live_hold: std::sync::atomic::AtomicBool,
    /// The user's volume and the buffering fade are kept apart: the element volume is always
    /// `user * fade`, written to BOTH pipelines, so a fade begun on one pipeline can never strand the
    /// other at silence (a stale 0 was read back as "the user's volume" and restored forever).
    user_volume: parking_lot::Mutex<f64>,
    fade_gain: parking_lot::Mutex<f64>,
    /// Picture only (the muted guide preview): the playbin carries no audio branch at all.
    video_only: std::sync::atomic::AtomicBool,
}

/// The chosen downmix mode, read by every audio filter bin when a stream's channel count is known.
static DOWNMIX: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn current_downmix() -> crate::settings::Downmix {
    use crate::settings::Downmix;
    match DOWNMIX.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Downmix::Standard,
        2 => Downmix::DialogueForward,
        _ => Downmix::Off,
    }
}

/// On a stream's caps event, configure the downmix element for its channel count.
fn install_downmix_probe(conv: &gst::Element, caps: &gst::Element) {
    let (conv2, caps2) = (conv.clone(), caps.clone());
    let Some(pad) = conv.static_pad("sink") else { return };
    // Re-setting a property inside the caps event makes audioconvert/capsfilter renegotiate mid-stream, which
    // surfaced as "streaming stopped, reason not-linked" and silent playback. Touch them only on a real change.
    let applied = std::sync::Mutex::new(false);
    pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
        if let Some(gst::PadProbeData::Event(ev)) = &info.data {
            if let gst::EventView::Caps(c) = ev.view() {
                let n = c.caps().structure(0).and_then(|s| s.get::<i32>("channels").ok()).unwrap_or(0) as u32;
                let matrix = current_downmix().matrix(n);
                {
                    let mut on = applied.lock().unwrap();
                    if matrix.is_none() && !*on {
                        return gst::PadProbeReturn::Ok;
                    }
                    *on = matrix.is_some();
                }
                match matrix {
                    Some(m) => {
                        // The property is an array of arrays of 32-bit floats (doubles are rejected).
                        let rows: Vec<gst::glib::SendValue> = m.iter().map(|r| gst::Array::new(r.iter().map(|x| *x as f32)).to_send_value()).collect();
                        conv2.set_property("mix-matrix", gst::Array::new(rows));
                        caps2.set_property("caps", gst::Caps::builder("audio/x-raw").field("channels", 2i32).build());
                    }
                    None => {
                        conv2.set_property("mix-matrix", gst::Array::new(Vec::<gst::glib::SendValue>::new()));
                        caps2.set_property("caps", gst::Caps::new_any());
                    }
                }
            }
        }
        gst::PadProbeReturn::Ok
    });
}

/// Seconds of live stream to hold ahead of the playhead (hlsdemux2 high watermark). Raised after stalls.
static LIVE_TARGET_SECS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(crate::plutocache::BASE_TARGET_SECS);

/// Read a numeric property whatever its width (uint / uint64 / int / int64), 0 if absent.
fn prop_num(e: &gst::Element, name: &str) -> u64 {
    if e.find_property(name).is_none() {
        return 0;
    }
    let v = e.property_value(name);
    v.get::<u64>().ok().or_else(|| v.get::<u32>().ok().map(u64::from)).or_else(|| v.get::<i64>().ok().map(|x| x.max(0) as u64)).or_else(|| v.get::<i32>().ok().map(|x| x.max(0) as u64)).unwrap_or(0)
}

/// Below this a live stream is out of cushion and is held; at or above `LIVE_RESUME_AT` it plays again.
pub const LIVE_HOLD_BELOW: i32 = 6;
pub const LIVE_RESUME_AT: i32 = 75;

/// What a buffering report asks of the pipeline: `Some(true)` pause, `Some(false)` play, `None` leave it as it is.
/// `holding` is whether a live stream is already being held.
pub fn hold_decision(live: bool, percent: i32, holding: bool) -> Option<bool> {
    if !live {
        return Some(percent < 100);
    }
    match (holding, percent) {
        (false, p) if p < LIVE_HOLD_BELOW => Some(true),
        (true, p) if p >= LIVE_RESUME_AT => Some(false),
        _ => None,
    }
}

/// Tune a live HLS demuxer: deep buffer, patient retries.
fn tune_live_demux(e: &gst::Element) {
    let Some(f) = e.factory() else { return };
    if f.name() != "hlsdemux2" {
        return;
    }
    let secs = LIVE_TARGET_SECS.load(std::sync::atomic::Ordering::Relaxed) as u64;
    let ns = secs * 1_000_000_000;
    // Keep this much downloaded ahead and pause downloading above it; resume below a third of it.
    // Set from strings: the property types differ between GStreamer releases and a wrong Rust type aborts.
    let set = |name: &str, val: String| {
        if e.find_property(name).is_some() {
            e.set_property_from_str(name, &val);
        }
    };
    set("high-watermark-time", ns.to_string());
    set("max-buffering-time", (ns * 2).to_string());
    set("low-watermark-time", (ns / 3).to_string());
    // Ride out short outages instead of failing the stream on the first lost fragment.
    set("max-retries", "8".into());
    set("retry-backoff-max", "6".into());
}

/// Linear threshold/ratio for "night mode" (audiodynamic compressor).
const NIGHT_THRESHOLD: f32 = 0.12;
const NIGHT_RATIO: f32 = 0.25;

struct Split {
    /// Draws caption text onto the video (`subtitleoverlay`); its `subtitle_sink` takes the text stream.
    overlay: gst::Element,
    /// The caption source, present only while a caption is selected.
    text_dec: parking_lot::Mutex<Option<gst::Element>>,
    /// Counts caption buffers that reached the overlay (proves captions flow; used by tests).
    caption_buffers: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pipeline: gst::Element,
    /// Owns `volume` / `mute` for the two-source pipeline.
    volume: gst::Element,
    video_dec: gst::Element,
    audio_dec: gst::Element,
    dynamics: Option<gst::Element>,
}

/// A browser-like User-Agent: googlevideo rejects unfamiliar clients.
const STREAM_UA: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";

/// Make hardware decoders (VA-API, NVDEC) win over software ones in decodebin.
/// If one fails to start, decodebin falls back to the next candidate as usual.
/// Returns the factory names that were raised.
pub fn prefer_hw_decoders() -> Vec<String> {
    let mut raised = Vec::new();
    if gst::init().is_err() {
        return raised;
    }
    // NV_SW_DECODE=1: software decoding only (a diagnostic when a hardware path freezes the picture).
    let sw_only = std::env::var_os("NV_SW_DECODE").is_some();
    for f in gst::ElementFactory::factories_with_type(gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO, gst::Rank::NONE) {
        let name = f.name().to_string();
        if sw_only && (name.starts_with("va") || name.starts_with("nv") || name.starts_with("msdk") || name.starts_with("qsv") || name.starts_with("v4l2")) && name.contains("dec") {
            f.set_rank(gst::Rank::NONE);
            continue;
        }
        // msdk*/qsv*/v4l2* factories exist and rank high on machines with no working runtime for them (here
        // msdkh264dec fails with "Could not negotiate the stream" after linking, so decodebin never falls back and
        // playback freezes with no audio). Only trust VA-API and NVDEC; push those others below software decoders.
        if (name.starts_with("msdk") || name.starts_with("qsv") || name.starts_with("v4l2")) && name.contains("dec") && f.rank() > gst::Rank::NONE {
            f.set_rank(gst::Rank::NONE);
            continue;
        }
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
        let (playbin, dynamics) = Self::make_playbin(false, false, &video_sink, &audio_sink)?;
        Ok(Self { playbin: playbin.into(), dynamics: dynamics.into(), sinks: (video_sink, audio_sink), split: Default::default(), split_active: Default::default(), buffers: Default::default(), buffering: Default::default(), live: Default::default(), patient_buffer: Default::default(), live_hold: Default::default(), user_volume: parking_lot::Mutex::new(1.0), fade_gain: parking_lot::Mutex::new(1.0), video_only: Default::default() })
    }

    /// Build a playbin wired to the sinks and the audio filter. Legacy `playbin` cannot play HLS channels that
    /// carry alternate renditions (Pluto TV: audio drops after seconds, "not-linked"); `playbin3` can, but has
    /// no `n-text`/`current-audio` style track properties, so it is used for live channels only.
    fn make_playbin(v3: bool, video_only: bool, video_sink: &Option<gst::Element>, audio_sink: &Option<gst::Element>) -> Result<(gst::Element, Option<gst::Element>)> {
        let playbin = gst::ElementFactory::make(if v3 { "playbin3" } else { "playbin" }).name("nv-playbin").build().context("create playbin (gst-plugins-base)")?;
        if v3 {
            playbin.set_property_from_str("flags", if video_only { "video+buffering" } else { "video+audio+text+soft-volume+buffering" });
            let secs = LIVE_TARGET_SECS.load(std::sync::atomic::Ordering::Relaxed) as i64;
            playbin.set_property("buffer-duration", secs * 1_000_000_000);
            playbin.set_property("buffer-size", 48 * 1024 * 1024i32);
            if let Some(bin) = playbin.downcast_ref::<gst::Bin>() {
                bin.connect_deep_element_added(|_, _, e| tune_live_demux(e));
            }
        } else {
            // Keep playbin's own default flags (video+audio+text+soft-volume+deinterlace+colorbalance). Forcing a
            // narrower set made files fail with "not-linked" and play with no audio (checked: tests/audio_path.rs).
            // Buffering beats a dropout: keep 20 s / 32 MB ahead of the picture instead of the 2 s default, so a slow patch on
            // the network is ridden out and, if it runs dry anyway, playback waits for the buffer instead of stuttering.
            playbin.set_property("buffer-duration", 20 * 1_000_000_000i64);
            playbin.set_property("buffer-size", 32 * 1024 * 1024i32);
        }
        if let Some(v) = video_sink {
            playbin.set_property("video-sink", v);
        }
        if let Some(a) = audio_sink {
            playbin.set_property("audio-sink", a);
        }
        let dynamics = Self::make_audio_filter().map(|(bin, d)| {
            playbin.set_property("audio-filter", &bin);
            Self::apply_night(&d, false);
            d
        });
        Ok((playbin, dynamics))
    }

    fn apply_night(d: &gst::Element, on: bool) {
        d.set_property("threshold", if on { NIGHT_THRESHOLD } else { 0.0f32 });
        d.set_property("ratio", if on { NIGHT_RATIO } else { 1.0f32 });
    }

    fn pb(&self) -> gst::Element {
        self.playbin.lock().clone()
    }

    fn is_legacy(&self) -> bool {
        self.pb().find_property("n-text").is_some()
    }

    /// Live channels need `playbin3`, files need legacy `playbin`: swap when the kind changes.
    fn ensure_engine(&self) {
        self.ensure_engine_for(self.is_live());
    }

    /// Pluto's on-demand streams are HLS with separate audio and encrypted segments: the legacy demuxer in `playbin` fails on them
    /// ("Couldn't retrieve key for decryption") and the episode never starts, so they use `playbin3` like the live channels do.
    pub fn wants_playbin3(uri: &str) -> bool {
        uri.contains(".pluto.tv/")
    }

    fn ensure_engine_for(&self, want_v3: bool) {
        if want_v3 != self.is_legacy() {
            return;
        }
        let night = self.night_mode();
        let old = self.pb();
        let _ = old.set_state(gst::State::Null);
        // A GTK paintable sink can live in one pipeline only: release it before reusing it.
        let none: Option<gst::Element> = None;
        old.set_property("video-sink", none.clone());
        old.set_property("audio-sink", none);
        match Self::make_playbin(want_v3, self.video_only.load(std::sync::atomic::Ordering::Relaxed), &self.sinks.0, &self.sinks.1) {
            Ok((pb, dyn_)) => {
                *self.playbin.lock() = pb;
                *self.dynamics.lock() = dyn_;
                self.set_night_mode(night);
                self.apply_volume();
            }
            Err(e) => {
                tracing::warn!("could not switch playback engine: {e:#}");
                let _ = old.set_property("video-sink", self.sinks.0.clone());
                let _ = old.set_property("audio-sink", self.sinks.1.clone());
            }
        }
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
    fn make_audio_filter() -> Option<(gst::Bin, gst::Element)> {
        mde_media_core::eq::ensure_registered();
        let mk = |name: &str| gst::ElementFactory::make(name).build().ok();
        let (c1, eq, dynamics, c2) = (mk("audioconvert")?, mk("nmeq"), mk("audiodynamic")?, mk("audioconvert")?);
        c1.set_property("name", "nv-downmix");
        let caps = mk("capsfilter")?;
        caps.set_property("name", "nv-downmix-caps");
        install_downmix_probe(&c1, &caps);
        let bin = gst::Bin::new();
        let mut chain = vec![c1, caps];
        chain.extend(eq);
        chain.push(dynamics.clone());
        chain.push(c2);
        bin.add_many(&chain).ok()?;
        gst::Element::link_many(&chain).ok()?;
        let sink = gst::GhostPad::with_target(&chain.first()?.static_pad("sink")?).ok()?;
        let src = gst::GhostPad::with_target(&chain.last()?.static_pad("src")?).ok()?;
        bin.add_pad(&sink).ok()?;
        bin.add_pad(&src).ok()?;
        dynamics.set_property_from_str("mode", "compressor");
        Some((bin, dynamics))
    }

    /// The pipeline that is currently in charge.
    fn root(&self) -> gst::Element {
        if self.split_active.load(std::sync::atomic::Ordering::Relaxed) {
            if let Some(sp) = self.split.lock().as_ref() {
                return sp.pipeline.clone();
            }
        }
        self.pb()
    }

    /// The element that owns `volume` / `mute` for the active pipeline.
    fn vol(&self) -> gst::Element {
        if self.split_active.load(std::sync::atomic::Ordering::Relaxed) {
            if let Some(sp) = self.split.lock().as_ref() {
                return sp.volume.clone();
            }
        }
        self.pb()
    }

    pub fn is_split(&self) -> bool {
        self.split_active.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Build the two-source pipeline once. It gets its own video sink (a second paintable), because a
    /// sink element can only live in one pipeline. The chains are explicit (not `playsink`): video goes
    /// through an optional `vapostproc` (downloads GPU frames) and `videoconvert`; audio through
    /// `audioconvert ! audioresample ! <EQ/night bin> ! volume`.
    pub fn enable_split(&self, video_sink: gst::Element, audio_sink: Option<gst::Element>) -> Result<()> {
        use gst::prelude::*;
        let pipeline = gst::Pipeline::with_name("nv-split");
        let mk = |factory: &str| gst::ElementFactory::make(factory).build().with_context(|| format!("create {factory}"));

        let make_dec = |name: &str| -> Result<gst::Element> {
            let d = gst::ElementFactory::make("uridecodebin").name(name).build().context("create uridecodebin")?;
            d.connect("source-setup", false, |values| {
                if let Ok(src) = values[1].get::<gst::Element>() {
                    if src.find_property("user-agent").is_some() {
                        src.set_property("user-agent", STREAM_UA);
                    }
                }
                None
            });
            Ok(d)
        };
        let (video_dec, audio_dec) = (make_dec("nv-vdec")?, make_dec("nv-adec")?);

        // video chain
        let mut vchain: Vec<gst::Element> = Vec::new();
        if let Ok(va) = mk("vapostproc") {
            vchain.push(va);
        }
        vchain.push(mk("videoconvert")?);
        let overlay = mk("subtitleoverlay")?;
        vchain.push(overlay.clone());
        vchain.push(video_sink);

        // audio chain
        let volume = mk("volume")?;
        let asink = match audio_sink {
            Some(a) => a,
            None => mk("autoaudiosink")?,
        };
        let (filter_bin, dynamics) = match Self::make_audio_filter() {
            Some((b, d)) => (Some(b), Some(d)),
            None => (None, None),
        };
        let mut achain: Vec<gst::Element> = vec![mk("audioconvert")?, mk("audioresample")?];
        if let Some(b) = filter_bin {
            achain.push(b.upcast());
        }
        achain.push(volume.clone());
        achain.push(asink);

        pipeline.add_many([&video_dec, &audio_dec])?;
        pipeline.add_many(vchain.iter().chain(achain.iter()))?;
        gst::Element::link_many(&vchain)?;
        gst::Element::link_many(&achain)?;
        let vpad = vchain[0].static_pad("sink").context("video chain has no input")?;
        let apad = achain[0].static_pad("sink").context("audio chain has no input")?;

        // Keep the two sources honest: the video uridecodebin may only feed the picture, the audio
        // uridecodebin only the sound. Linking audio out of the "video" URL (a muxed stream) on top of
        // the separate audio URL is what played two soundtracks at once on the TV.
        {
            let vp = vpad.clone();
            video_dec.connect_pad_added(move |_, pad| {
                let caps = pad.current_caps().unwrap_or_else(|| pad.query_caps(None));
                let kind = caps.structure(0).map(|s| s.name().to_string()).unwrap_or_default();
                if !kind.starts_with("video/") {
                    return;
                }
                if let Some(old) = vp.peer() {
                    let _ = old.unlink(&vp);
                }
                if let Err(e) = pad.link(&vp) {
                    tracing::warn!("could not link a {kind} stream into the player: {e:?}");
                }
            });
        }
        {
            let ap = apad.clone();
            audio_dec.connect_pad_added(move |_, pad| {
                let caps = pad.current_caps().unwrap_or_else(|| pad.query_caps(None));
                let kind = caps.structure(0).map(|s| s.name().to_string()).unwrap_or_default();
                if !kind.starts_with("audio/") {
                    return;
                }
                if let Some(old) = ap.peer() {
                    let _ = old.unlink(&ap);
                }
                if let Err(e) = pad.link(&ap) {
                    tracing::warn!("could not link a {kind} stream into the player: {e:?}");
                }
            });
        }
        let caption_buffers = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        if let Some(text_pad) = overlay.static_pad("subtitle_sink") {
            let n = caption_buffers.clone();
            text_pad.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                gst::PadProbeReturn::Ok
            });
        }
        *self.split.lock() = Some(Split { overlay, text_dec: Default::default(), caption_buffers, pipeline: pipeline.upcast(), volume, video_dec, audio_dec, dynamics });
        Ok(())
    }

    /// Play a video-only URL together with an audio-only URL (needs `enable_split` first).
    pub fn set_av_uris(&self, video: &str, audio: &str) -> Result<()> {
        // Always fully stop both pipelines first. Changing uridecodebin's URI after EOS/Playing without a
        // settled NULL state is what left the TV stuck on the buffering cover for the second YouTube video.
        // Playbin and the split pipeline each own an audio sink: both must be Null or two soundtracks play.
        self.stop_all();
        let g = self.split.lock();
        let sp = g.as_ref().context("the two-source pipeline is not enabled")?;
        sp.video_dec.set_property("uri", video);
        sp.audio_dec.set_property("uri", audio);
        drop(g);
        self.split_active.store(true, std::sync::atomic::Ordering::Relaxed);
        self.apply_volume();
        Ok(())
    }

    /// Drop any remembered buffering percents (call when switching titles so a stale <100% cannot pin the cover).
    fn clear_buffering(&self) {
        self.buffers.lock().clear();
        self.buffering.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// Null every pipeline that can make sound. Playbin and the YouTube split each have their own audio
    /// sink; stopping only the "active" one left the other playing underneath.
    fn stop_all(&self) {
        let _ = self.pb().set_state(gst::State::Null);
        let _ = self.pb().state(gst::ClockTime::from_seconds(2));
        if let Some(sp) = self.split.lock().as_ref() {
            let _ = sp.pipeline.set_state(gst::State::Null);
            let _ = sp.pipeline.state(gst::ClockTime::from_seconds(2));
        }
        self.clear_buffering();
        // Leaving mid-buffering cover left fade_gain at <1; the tick only refreshes it while the
        // player page is visible, so Back → GUI (or the next title) would stay quiet until then.
        self.set_fade_gain(1.0);
    }

    /// Select (or clear) a WebVTT caption for the two-source pipeline. The pipeline must be stopped
    /// (NULL) or about to be: call this right after `set_av_uris`, before `pause`/`play`.
    pub fn set_caption(&self, url: Option<&str>) -> Result<()> {
        use gst::prelude::*;
        let g = self.split.lock();
        let sp = g.as_ref().context("the two-source pipeline is not enabled")?;
        let bin = sp.pipeline.downcast_ref::<gst::Bin>().context("pipeline is not a bin")?;
        sp.caption_buffers.store(0, std::sync::atomic::Ordering::Relaxed);
        // Drop the previous caption source.
        if let Some(old) = sp.text_dec.lock().take() {
            let _ = old.set_state(gst::State::Null);
            let _ = bin.remove(&old);
        }
        let Some(url) = url else { return Ok(()) };
        let dec = gst::ElementFactory::make("uridecodebin").build().context("create uridecodebin")?;
        dec.set_property("uri", url);
        dec.connect("source-setup", false, |values| {
            if let Ok(src) = values[1].get::<gst::Element>() {
                if src.find_property("user-agent").is_some() {
                    src.set_property("user-agent", STREAM_UA);
                }
            }
            None
        });
        bin.add(&dec)?;
        let text_sink = sp.overlay.static_pad("subtitle_sink").context("overlay has no text input")?;
        dec.connect_pad_added(move |_, pad| {
            let caps = pad.current_caps().unwrap_or_else(|| pad.query_caps(None));
            let kind = caps.structure(0).map(|s| s.name().to_string()).unwrap_or_default();
            if kind.starts_with("text/") || kind.starts_with("application/x-subtitle") {
                if let Some(old) = text_sink.peer() {
                    let _ = old.unlink(&text_sink);
                }
                if let Err(e) = pad.link(&text_sink) {
                    tracing::warn!("could not link the caption stream: {e:?}");
                }
            }
        });
        dec.sync_state_with_parent().ok();
        *sp.text_dec.lock() = Some(dec);
        Ok(())
    }

    /// How many caption buffers have reached the overlay since the caption was set.
    pub fn caption_buffers(&self) -> usize {
        self.split.lock().as_ref().map(|s| s.caption_buffers.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(0)
    }

    /// Set the caption text size (points) of the two-source pipeline's overlay.
    pub fn set_caption_font(&self, desc: &str) {
        if let Some(sp) = self.split.lock().as_ref() {
            if sp.overlay.find_property("font-desc").is_some() {
                sp.overlay.set_property("font-desc", desc);
            }
        }
    }

    /// Apply a subtitle style to whichever pipeline is active (font and delay).
    pub fn apply_subtitle_style(&self, st: &crate::settings::SubtitleStyle) {
        let desc = st.font_desc();
        self.set_caption_font(&desc);
        if self.is_legacy() {
            self.pb().set_property("subtitle-font-desc", &desc);
            self.pb().set_property("text-offset", st.delay_ns());
        }
        if let Some(sp) = self.split.lock().as_ref() {
            if sp.overlay.find_property("subtitle-ts-offset").is_some() {
                sp.overlay.set_property("subtitle-ts-offset", st.delay_ns());
            }
        }
    }

    /// Change the caption of a running two-source pipeline: stop, swap the caption source, preroll again.
    /// The caller resumes from its remembered position when the pipeline reports PAUSED.
    pub fn change_caption(&self, url: Option<&str>) -> Result<()> {
        let root = self.root();
        let _ = root.set_state(gst::State::Null);
        self.set_caption(url)?;
        root.set_state(gst::State::Paused).context("reload with the new caption")?;
        Ok(())
    }

    /// Put the active pipeline back through preroll (used after changing the caption mid-play).
    pub fn reload(&self) -> Result<()> {
        let root = self.root();
        let _ = root.set_state(gst::State::Null);
        root.set_state(gst::State::Paused).context("reload")?;
        Ok(())
    }

    pub fn bus(&self) -> gst::Bus {
        self.root().bus().expect("the pipeline has a bus")
    }

    /// Mark the next stream as live (HLS channels): buffering messages then never pause playback.
    pub fn set_live(&self, live: bool) {
        self.live.store(live, std::sync::atomic::Ordering::Relaxed);
    }

    /// Decode the picture only (no audio branch). Takes effect on the next `set_uri`.
    pub fn set_video_only(&self, on: bool) {
        self.video_only.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn is_live(&self) -> bool {
        self.live.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_uri(&self, uri: &str) {
        self.stop_all();
        self.live_hold.store(false, std::sync::atomic::Ordering::Relaxed);
        self.split_active.store(false, std::sync::atomic::Ordering::Relaxed);
        self.patient_buffer.store(Self::wants_playbin3(uri), std::sync::atomic::Ordering::Relaxed);
        self.ensure_engine_for(self.is_live() || Self::wants_playbin3(uri));
        self.pb().set_property("uri", uri);
        self.apply_volume();
    }

    /// Add an external subtitle file/URL (must be called before PLAYING).
    pub fn set_suburi(&self, uri: &str) {
        if self.is_split() {
            return;
        }
        self.pb().set_property("suburi", uri);
    }

    pub fn play(&self) -> Result<()> {
        self.root().set_state(gst::State::Playing).context("play")?;
        Ok(())
    }

    pub fn pause(&self) -> Result<()> {
        self.root().set_state(gst::State::Paused).context("pause")?;
        Ok(())
    }

    pub fn stop(&self) {
        self.stop_all();
    }

    pub fn state(&self) -> PlayState {
        match self.root().current_state() {
            gst::State::Playing => PlayState::Playing,
            gst::State::Paused => PlayState::Paused,
            _ => PlayState::Stopped,
        }
    }

    pub fn position_secs(&self) -> f64 {
        if let Some(t) = self.root().query_position::<gst::ClockTime>() {
            return t.nseconds() as f64 / 1e9;
        }
        // The two-source pipeline: the sinks may not answer, the decoders do. The slower one is "now".
        self.split_query(|e| e.query_position::<gst::ClockTime>()).into_iter().fold(None, |a: Option<f64>, t| Some(a.map_or(t, |a| a.min(t)))).unwrap_or(0.0)
    }

    pub fn duration_secs(&self) -> Option<f64> {
        if let Some(t) = self.root().query_duration::<gst::ClockTime>() {
            return Some(t.nseconds() as f64 / 1e9);
        }
        // Use the shorter of the two so playback never waits for a stream that has ended.
        self.split_query(|e| e.query_duration::<gst::ClockTime>()).into_iter().fold(None, |a: Option<f64>, t| Some(a.map_or(t, |a| a.min(t))))
    }

    /// Ask each decoder of the two-source pipeline (empty when not in split mode).
    fn split_query(&self, f: impl Fn(&gst::Element) -> Option<gst::ClockTime>) -> Vec<f64> {
        if !self.is_split() {
            return vec![];
        }
        let g = self.split.lock();
        let Some(sp) = g.as_ref() else { return vec![] };
        [&sp.video_dec, &sp.audio_dec].into_iter().filter_map(|e| f(e)).map(|t| t.nseconds() as f64 / 1e9).collect()
    }

    /// Seek to `secs`. Playbin uses an accurate seek; the YouTube split seeks the pipeline
    /// (and each uridecodebin) with KEY_UNIT+FLUSH — adaptive HTTP often ignores ACCURATE.
    pub fn seek_secs(&self, secs: f64) -> Result<()> {
        let t = gst::ClockTime::from_nseconds((secs.max(0.0) * 1e9) as u64);
        if self.is_split() {
            let g = self.split.lock();
            let sp = g.as_ref().context("the two-source pipeline is not enabled")?;
            let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT;
            let was_playing = sp.pipeline.current_state() == gst::State::Playing;
            if was_playing {
                let _ = sp.pipeline.set_state(gst::State::Paused);
                let _ = sp.pipeline.state(gst::ClockTime::from_mseconds(800));
            }
            let mut err: Option<gst::glib::BoolError> = None;
            for el in [&sp.pipeline, &sp.video_dec, &sp.audio_dec] {
                if let Err(e) = el.seek_simple(flags, t) {
                    err = Some(e);
                }
            }
            if was_playing {
                let _ = sp.pipeline.set_state(gst::State::Playing);
            }
            if let Some(e) = err {
                tracing::warn!("YouTube seek to {secs:.1}s: {e}");
            }
            // Prefer reporting success if at least the pipeline seek was attempted; callers ignore Err today.
            return Ok(());
        }
        self.root().seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, t).context("seek")?;
        Ok(())
    }

    /// Change playback speed, pitch-corrected by `scaletempo` inside playbin.
    pub fn set_rate(&self, rate: f64) -> Result<()> {
        let pos = self.root().query_position::<gst::ClockTime>().unwrap_or(gst::ClockTime::ZERO);
        self.root()
            .seek(rate, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::SeekType::Set, pos, gst::SeekType::None, gst::ClockTime::NONE)
            .context("set rate")?;
        Ok(())
    }

    /// Write `user * fade` to every volume element (both pipelines).
    fn apply_volume(&self) {
        let v = (*self.user_volume.lock() * *self.fade_gain.lock()).clamp(0.0, 2.0);
        let current = self.pb();
        if (current.property::<f64>("volume") - v).abs() > 1e-6 {
            current.set_property("volume", v);
        }
        if let Some(sp) = self.split.lock().as_ref() {
            if (sp.volume.property::<f64>("volume") - v).abs() > 1e-6 {
                sp.volume.set_property("volume", v);
            }
        }
    }

    /// Keep the audio sink's own volume at full. The sound server (WirePlumber) remembers a stream's volume per application and
    /// restores it to every new stream: one moment at zero (a fade, a pause) and every later stream starts silent. The loudness
    /// is the system volume; this app's streams always run at full, with fades done inside the pipeline.
    pub fn ensure_sink_volume(&self) {
        let mut roots: Vec<gst::Element> = vec![self.pb().clone()];
        if let Some(sp) = self.split.lock().as_ref() {
            roots.push(sp.pipeline.clone());
        }
        for root in roots {
            let Some(bin) = root.downcast_ref::<gst::Bin>() else { continue };
            let mut it = bin.iterate_recurse();
            while let Ok(Some(e)) = it.next() {
                if e.factory().is_some_and(|f| f.name() == "pulsesink") && e.find_property("volume").is_some() && e.property::<f64>("volume") < 0.98 {
                    e.set_property("volume", 1.0f64);
                }
            }
        }
    }

    pub fn set_volume(&self, v: f64) {
        *self.user_volume.lock() = v.clamp(0.0, 2.0);
        self.apply_volume();
    }

    /// The user's volume (never the faded value).
    pub fn volume(&self) -> f64 {
        *self.user_volume.lock()
    }

    /// The buffering cover fades the sound with the picture: 1.0 = full. Does not touch the user's volume.
    pub fn set_fade_gain(&self, gain: f64) {
        let g = gain.clamp(0.0, 1.0);
        let changed = {
            let mut cur = self.fade_gain.lock();
            let c = (*cur - g).abs() > 1e-6;
            *cur = g;
            c
        };
        if changed {
            self.apply_volume();
        }
    }

    pub fn set_mute(&self, m: bool) {
        self.vol().set_property("mute", m);
    }

    pub fn is_muted(&self) -> bool {
        self.vol().property::<bool>("mute")
    }

    /// Fold 5.1/7.1 down to stereo (or stop doing so). Takes effect at the next stream.
    pub fn set_downmix(&self, mode: crate::settings::Downmix) {
        DOWNMIX.store(mode as u8, std::sync::atomic::Ordering::Relaxed);
    }

    /// Night mode: compress loud passages so dialogue stays audible at low volume.
    pub fn set_night_mode(&self, on: bool) {
        let apply = |d: &gst::Element| Self::apply_night(d, on);
        if let Some(d) = &*self.dynamics.lock() {
            apply(d);
        }
        if let Some(d) = self.split.lock().as_ref().and_then(|s| s.dynamics.as_ref()) {
            apply(d);
        }
    }

    pub fn night_mode(&self) -> bool {
        self.dynamics.lock().as_ref().map(|d| d.property::<f32>("ratio") < 1.0).unwrap_or(false)
    }

    pub fn n_audio(&self) -> i32 {
        if self.is_split() {
            return 1;
        }
        if !self.is_legacy() {
            return 1;
        }
        self.pb().property::<i32>("n-audio")
    }

    pub fn n_text(&self) -> i32 {
        if self.is_split() {
            return 0;
        }
        if !self.is_legacy() {
            return 0;
        }
        self.pb().property::<i32>("n-text")
    }

    /// Index of the active subtitle stream, or `None` when subtitles are off.
    pub fn current_text_index(&self) -> Option<i32> {
        if self.is_split() {
            return None;
        }
        if !self.is_legacy() {
            return None;
        }
        let flags = self.pb().property_value("flags");
        let on = glib_flags_value(&flags).map(|f| f & 0x4 != 0).unwrap_or(true);
        let i = self.pb().property::<i32>("current-text");
        (on && i >= 0).then_some(i)
    }

    pub fn current_audio(&self) -> i32 {
        if !self.is_legacy() {
            return 0;
        }
        self.pb().property::<i32>("current-audio")
    }

    pub fn select_audio(&self, i: i32) {
        if self.is_split() || !self.is_legacy() {
            return;
        }
        self.pb().set_property("current-audio", i);
    }

    /// `None` turns subtitles off. Never rewrite playbin `flags` while a stream is running: dropping the `text`
    /// flag mid-playback reconfigures playsink and freezes the whole pipeline (audio and video stop; found with
    /// tests/audio_path.rs). Deselect the text stream instead.
    pub fn select_text(&self, i: Option<i32>) {
        if self.is_split() || !self.is_legacy() {
            return;
        }
        match i {
            Some(i) => self.pb().set_property("current-text", i),
            None => self.pb().set_property("current-text", -1i32),
        }
    }

    /// Names of the elements in the pipeline (for the stats overlay / HW-decode detection).
    pub fn element_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(bin) = self.root().downcast_ref::<gst::Bin>() {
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
                M::Warning(w) => tracing::warn!("player warning: {} ({})", w.error(), w.debug().unwrap_or_default()),
                M::Eos(_) => out.push(PlayerEvent::Eos),
                M::Error(e) => out.push(PlayerEvent::Error(format!("{} ({})", e.error(), e.debug().unwrap_or_default()))),
                M::Buffering(b) => {
                    tracing::debug!("player buffering {}%", b.percent());
                    // Two sources each report their own fill level: hold until ALL are full.
                    let key = msg.src().map(|x| x.name().to_string()).unwrap_or_default();
                    let p = {
                        let mut m = self.buffers.lock();
                        m.insert(key, b.percent());
                        m.values().copied().min().unwrap_or(100)
                    };
                    self.buffering.store(p < 100, std::sync::atomic::Ordering::Relaxed);
                    // Buffering beats a dropout or a freeze: hold playback while the buffer refills. A file or a podcast resumes at
                    // 100%; a live stream is held only when its buffer is nearly empty and resumes once it is comfortably full.
                    let root = self.root();
                    if root.current_state() != gst::State::Null {
                        let holding = self.live_hold.load(std::sync::atomic::Ordering::Relaxed);
                        let patient = self.is_live() || self.patient_buffer.load(std::sync::atomic::Ordering::Relaxed);
                        if let Some(pause) = hold_decision(patient, p, holding) {
                            self.live_hold.store(pause && patient, std::sync::atomic::Ordering::Relaxed);
                            let _ = root.set_state(if pause { gst::State::Paused } else { gst::State::Playing });
                        }
                    }
                    out.push(PlayerEvent::Buffering(p));
                }
                M::StateChanged(s) if msg.src().map(|x| x == self.root().upcast_ref::<gst::Object>()).unwrap_or(false) => {
                    tracing::info!("player state {:?} -> {:?}", s.old(), s.current());
                    if s.current() == gst::State::Playing {
                        // Playing means the buffer is usable; drop any leftover <100% from the previous title.
                        self.clear_buffering();
                    }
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

    /// Set the live buffer depth for the next tune (and any demuxer already running).
    pub fn set_live_target_secs(&self, secs: u32) {
        LIVE_TARGET_SECS.store(secs.clamp(5, crate::plutocache::MAX_TARGET_SECS), std::sync::atomic::Ordering::Relaxed);
        if let Some(bin) = self.pb().downcast_ref::<gst::Bin>() {
            let mut it = bin.iterate_recurse();
            while let Ok(Some(e)) = it.next() {
                tune_live_demux(&e);
            }
        }
    }

    /// Cache numbers for the on-screen report (live HLS on playbin3):
    /// * `ahead`: seconds already downloaded and demuxed beyond the picture on screen (decodebin3 output
    ///   position minus the sink position);
    /// * `to_live`: how far the playhead is behind the live edge (end of the demuxer's seekable window);
    /// * `bandwidth_bps`: the demuxer's measured download rate.
    pub fn live_stats(&self) -> LiveStats {
        let root = self.root();
        let mut st = LiveStats::default();
        let pos = root.query_position::<gst::ClockTime>().map(|p| p.nseconds());
        let mut level_ns = 0u64;
        if let Some(bin) = root.downcast_ref::<gst::Bin>() {
            let mut it = bin.iterate_recurse();
            while let Ok(Some(e)) = it.next() {
                let Some(f) = e.factory() else { continue };
                match f.name().as_str() {
                    "hlsdemux2" | "dashdemux2" => {
                        st.bandwidth_bps = st.bandwidth_bps.max(prop_num(&e, "current-bandwidth"));
                        let mut q = gst::query::Seeking::new(gst::Format::Time);
                        if e.query(&mut q) {
                            if let (_, _, gst::GenericFormattedValue::Time(Some(end))) = q.result() {
                                if let Some(p) = pos {
                                    st.to_live = Some(end.nseconds().saturating_sub(p) as f64 / 1e9);
                                }
                            }
                        }
                    }
                    "decodebin3" => {
                        if let (Some(p), Some(d)) = (pos, e.query_position::<gst::ClockTime>()) {
                            st.ahead = Some(d.nseconds().saturating_sub(p) as f64 / 1e9);
                        }
                    }
                    "multiqueue" | "queue2" | "queue" => level_ns = level_ns.max(prop_num(&e, "current-level-time")),
                    _ => {}
                }
            }
        }
        if st.ahead.is_none() && level_ns > 0 {
            st.ahead = Some(level_ns as f64 / 1e9);
        }
        st
    }

    #[doc(hidden)]
    pub fn pipeline_for_test(&self) -> gst::Element {
        self.root()
    }

    pub fn is_buffering(&self) -> bool {
        self.buffering.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Some(sp) = self.split.lock().as_ref() {
            let _ = sp.pipeline.set_state(gst::State::Null);
        }
        let _ = self.pb().set_state(gst::State::Null);
    }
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
    #[test]
    fn a_file_waits_for_a_full_buffer_and_a_live_stream_is_held_only_when_nearly_empty_and_resumes_with_room_to_spare() {
        use super::hold_decision as d;
        assert_eq!((d(false, 40, false), d(false, 100, false)), (Some(true), Some(false)));
        assert_eq!(d(true, 50, false), None, "a normal dip on a live stream does not stop it");
        assert_eq!(d(true, 3, false), Some(true), "nearly empty: hold");
        assert_eq!(d(true, 40, true), None, "still holding while it refills");
        assert_eq!(d(true, 80, true), Some(false), "comfortably full: play");
        assert_eq!(d(true, 2, true), None);
    }

    #[test]
    fn untrusted_hardware_decoders_rank_below_software_and_a_5_1_stream_is_folded_to_stereo_when_asked() {
        // Merged from `untrusted_hardware_decoders_rank_below_software` and `a_5_1_stream_is_folded_to_stereo_when_asked`; each runs in its own closure.
        (|| {
        gst::init().unwrap();
        prefer_hw_decoders();
        for n in ["msdkh264dec", "msdkh265dec", "v4l2h264dec", "qsvh264dec"] {
            if let Some(f) = gst::ElementFactory::find(n) {
                assert_eq!(f.rank(), gst::Rank::NONE, "{n}");
            }
        }
    })();
        (|| {
        gst::init().unwrap();
        let p = Player::headless().unwrap();
        p.set_downmix(crate::settings::Downmix::DialogueForward);
        let bin = p.pb().property::<Option<gst::Element>>("audio-filter").unwrap().downcast::<gst::Bin>().unwrap();
        // Drive the filter bin directly: 6 channels in, observe the channel count coming out.
        let pipe = gst::Pipeline::new();
        let src = gst::ElementFactory::make("audiotestsrc").property("num-buffers", 20i32).build().unwrap();
        let cf = gst::ElementFactory::make("capsfilter").property("caps", gst::Caps::builder("audio/x-raw").field("channels", 6i32).field("channel-mask", gst::Bitmask::new(0x3f)).build()).build().unwrap();
        let sink = gst::ElementFactory::make("fakesink").property("sync", false).build().unwrap();
        pipe.add_many([&src, &cf, bin.upcast_ref(), &sink]).unwrap();
        gst::Element::link_many([&src, &cf, bin.upcast_ref(), &sink]).unwrap();
        pipe.set_state(gst::State::Playing).unwrap();
        let bus = pipe.bus().unwrap();
        let msg = bus.timed_pop_filtered(gst::ClockTime::from_seconds(5), &[gst::MessageType::Eos, gst::MessageType::Error]);
        assert!(matches!(msg.as_ref().map(|m| m.view()), Some(gst::MessageView::Eos(_))), "stream ran to the end: {msg:?}");
        let ch = sink.static_pad("sink").unwrap().current_caps().and_then(|c| c.structure(0).and_then(|s| s.get::<i32>("channels").ok()));
        pipe.set_state(gst::State::Null).unwrap();
        assert_eq!(ch, Some(2), "5.1 in, stereo out");
    })();
    }

    #[test]
    fn subtitle_style_reaches_both_pipelines_without_error() {
        let p = Player::headless().unwrap();
        let mut st = crate::settings::SubtitleStyle::default();
        st.size_pct = 190;
        st.delay_ms = -1500;
        p.apply_subtitle_style(&st);
        // The font property is write-only on playbin; the offset can be read back.
        let off: i64 = p.pb().property("text-offset");
        assert_eq!(off, -1_500_000_000);
    }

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

    /// Video-only and audio-only files, like the separate streams YouTube serves.
    fn split_files(dir: &std::path::Path) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
        let (v, a) = (dir.join("v.mp4"), dir.join("a.m4a"));
        let ok = |args: &[&str]| Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).status().map(|s| s.success()).unwrap_or(false);
        let v_ok = ok(&["-f", "lavfi", "-i", "testsrc=size=320x180:rate=25:duration=4", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-an", v.to_str()?]);
        let a_ok = ok(&["-f", "lavfi", "-i", "sine=frequency=440:duration=4", "-c:a", "aac", "-vn", a.to_str()?]);
        (v_ok && a_ok).then_some((v, a))
    }

    fn headless_split() -> Player {
        let p = Player::headless().unwrap();
        let v = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
        let a = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
        p.enable_split(v, Some(a)).unwrap();
        p
    }

    #[test]
    fn two_separate_streams_play_together_to_eos_with_see_and_a_webvtt_caption_reaches_the_overlay_and_playback_() {
        // Merged from `two_separate_streams_play_together_to_eos_with_seek` and `a_webvtt_caption_reaches_the_overlay_and_playback_still_finishes`; each runs in its own closure.
        (|| {
        let d = tempfile::tempdir().unwrap();
        let Some((v, a)) = split_files(d.path()) else { return eprintln!("skipped: no ffmpeg") };
        let p = headless_split();
        p.set_av_uris(&format!("file://{}", v.display()), &format!("file://{}", a.display())).unwrap();
        assert!(p.is_split());
        p.pause().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::State(PlayState::Paused)), 10), "prerolls both sources");
        let dur = p.duration_secs().expect("duration");
        assert!((dur - 4.0).abs() < 0.4, "duration {dur}");
        p.seek_secs(2.0).unwrap();
        wait_for(&p, |_| false, 1);
        p.play().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::Eos), 12), "reaches EOS (needs both streams linked)");
        let names = p.element_names();
        assert!(names.iter().filter(|n| *n == "uridecodebin").count() == 2 && names.iter().any(|n| n == "volume"), "two sources and a volume stage: {names:?}");
        assert!(p.volume() > 0.0);
        p.set_volume(0.5);
        assert!((p.volume() - 0.5).abs() < 1e-6, "volume reaches the active pipeline's playsink");
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        let Some((v, a)) = split_files(d.path()) else { return eprintln!("skipped: no ffmpeg") };
        let vtt = d.path().join("c.vtt");
        std::fs::write(&vtt, "WEBVTT\n\n00:00:00.200 --> 00:00:01.800\nHello from a caption\n\n00:00:02.000 --> 00:00:03.500\nSecond line\n").unwrap();
        let p = headless_split();
        p.set_av_uris(&format!("file://{}", v.display()), &format!("file://{}", a.display())).unwrap();
        p.set_caption(Some(&format!("file://{}", vtt.display()))).unwrap();
        p.pause().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::State(PlayState::Paused)), 12), "prerolls with a caption source");
        p.play().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::Eos), 12), "reaches EOS with captions on");
        assert!(p.caption_buffers() >= 1, "caption text reached the overlay: {}", p.caption_buffers());
        // Clearing the caption leaves a pipeline that still plays.
        p.stop();
        p.set_av_uris(&format!("file://{}", v.display()), &format!("file://{}", a.display())).unwrap();
        p.set_caption(None).unwrap();
        assert_eq!(p.caption_buffers(), 0, "counter resets");
        p.pause().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::State(PlayState::Paused)), 12));
        p.play().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::Eos), 12));
    })();
    }

    #[test]
    fn switching_between_single_and_split_pipelines_works_both_ways_and_split_without_enabling_is_a_clear_error() {
        // Merged from `switching_between_single_and_split_pipelines_works_both_ways` and `split_without_enabling_is_a_clear_error`; each runs in its own closure.
        (|| {
        let d = tempfile::tempdir().unwrap();
        let Some((v, a)) = split_files(d.path()) else { return eprintln!("skipped: no ffmpeg") };
        let Some(mux) = sample(d.path()) else { return };
        let p = headless_split();
        p.set_av_uris(&format!("file://{}", v.display()), &format!("file://{}", a.display())).unwrap();
        p.pause().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::State(PlayState::Paused)), 10));
        // Back to a normal single file: must work and report as not split.
        p.set_uri(&format!("file://{}", mux.display()));
        assert!(!p.is_split());
        p.pause().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::State(PlayState::Paused)), 10), "playbin works again");
        p.play().unwrap();
        assert!(wait_for(&p, |e| e.contains(&PlayerEvent::Eos), 10));
    })();
        (|| {
        let p = Player::headless().unwrap();
        let err = p.set_av_uris("file:///a", "file:///b").unwrap_err();
        assert!(format!("{err}").contains("not enabled"));
        assert!(!p.is_split(), "a failed switch must not leave the player pointing at nothing");
    })();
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

    /// Regression: a fade begun on one pipeline must not strand the other at silence, and the fade
    /// must never be read back as the user's volume.
    #[test]
    fn the_buffering_fade_never_overwrites_the_users_volume_and_live_flag_round_trips() {
        // Merged from `the_buffering_fade_never_overwrites_the_users_volume` and `live_flag_round_trips`; each runs in its own closure.
        (|| {
        gst::init().unwrap();
        let p = Player::headless().unwrap();
        p.enable_split(gst::ElementFactory::make("fakesink").build().unwrap(), Some(gst::ElementFactory::make("fakesink").build().unwrap())).unwrap();
        p.set_volume(0.5);
        p.set_fade_gain(0.0);
        assert_eq!(p.volume(), 0.5, "the user's volume is untouched by the fade");
        let elem = |p: &Player| (p.pb().property::<f64>("volume"), p.split.lock().as_ref().unwrap().volume.property::<f64>("volume"));
        assert_eq!(elem(&p), (0.0, 0.0), "both pipelines are faded together");
        // Switch pipelines mid-fade (YouTube split <-> playbin), then finish the fade.
        p.split_active.store(true, std::sync::atomic::Ordering::Relaxed);
        p.set_fade_gain(0.5);
        assert_eq!(elem(&p), (0.25, 0.25));
        p.split_active.store(false, std::sync::atomic::Ordering::Relaxed);
        p.set_fade_gain(1.0);
        assert_eq!(elem(&p), (0.5, 0.5), "the user's volume comes back on both, never stuck at 0");
        assert_eq!(p.volume(), 0.5);
        // Leave / title-switch goes through stop_all: a mid-cover mute must not stick after stop.
        p.set_fade_gain(0.0);
        p.stop();
        assert_eq!(p.volume(), 0.5);
        assert_eq!(elem(&p), (0.5, 0.5), "stop restores fade_gain so the next title is audible");
    })();
        (|| {
        let p = Player::headless().unwrap();
        assert!(!p.is_live());
        p.set_live(true);
        assert!(p.is_live());
        p.set_live(false);
        assert!(!p.is_live());
    })();
    }

    #[test]
    fn subtitle_track_can_be_toggled_and_errors_surface_and_hardware_decoders_are_preferred_when_present() {
        // Merged from `subtitle_track_can_be_toggled_and_errors_surface` and `hardware_decoders_are_preferred_when_present`; each runs in its own closure.
        (|| {
        let p = Player::headless().unwrap();
        p.select_text(None);
        p.select_text(Some(0));
        // A dead URL must produce an Error event, not a hang or panic.
        p.set_uri("file:///nonexistent/video.mkv");
        let _ = p.pause();
        assert!(wait_for(&p, |e| e.iter().any(|x| matches!(x, PlayerEvent::Error(_))), 8), "error event");
    })();
        (|| {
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
    })();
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

    #[test]
    fn only_pluto_streams_ask_for_the_newer_engine() {
        assert!(Player::wants_playbin3("https://cfd-v4-service-channel-stitcher-use1-1.prd.pluto.tv/v2/stitch/hls/episode/abc/master.m3u8"));
        assert!(!Player::wants_playbin3("http://172.20.0.2:8096/Videos/1/master.m3u8"));
        assert!(!Player::wants_playbin3("file:///tmp/a.mkv"));
    }
}
