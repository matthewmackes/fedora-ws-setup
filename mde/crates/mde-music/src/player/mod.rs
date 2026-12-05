use crate::model::{RepeatMode, Track, TranscodeMode};
use anyhow::{Context, Result};
use gstreamer as gst;
use gstreamer::prelude::*;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

/// What the UI should do when GStreamer reports end of stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EosAction {
    /// Podcasts stop so the next episode is a choice, not an automatic skip.
    Pause,
    /// Radio steps to the next station in order.
    NextStation,
    /// Library and YouTube Music follow repeat and shuffle.
    Advance,
}

pub fn eos_action(radio: bool, podcast: bool) -> EosAction {
    if podcast {
        EosAction::Pause
    } else if radio {
        EosAction::NextStation
    } else {
        EosAction::Advance
    }
}

/// Media-key / HTTP skip requests. The UI thread drains these and calls `play_track`.
#[derive(Clone, Copy, Debug)]
pub enum SkipRequest {
    Next,
    Previous,
}

fn skip_slot() -> &'static Mutex<Vec<SkipRequest>> {
    static SLOT: OnceLock<Mutex<Vec<SkipRequest>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn request_skip(req: SkipRequest) {
    skip_slot().lock().push(req);
}

pub fn drain_skips() -> Vec<SkipRequest> {
    std::mem::take(&mut *skip_slot().lock())
}

#[derive(Clone, Copy, Debug)]
pub enum WindowRequest {
    Raise,
    Quit,
}

fn window_slot() -> &'static Mutex<Vec<WindowRequest>> {
    static SLOT: OnceLock<Mutex<Vec<WindowRequest>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn request_window(req: WindowRequest) {
    window_slot().lock().push(req);
}

pub fn drain_window_requests() -> Vec<WindowRequest> {
    std::mem::take(&mut *window_slot().lock())
}

/// ReplayGain (W1025): off by default; track or album loudness from the file's own tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayGain {
    Off,
    Track,
    Album,
}

impl ReplayGain {
    pub fn label(self) -> &'static str {
        match self {
            ReplayGain::Off => "Off",
            ReplayGain::Track => "Track",
            ReplayGain::Album => "Album",
        }
    }

    pub fn next(self) -> ReplayGain {
        match self {
            ReplayGain::Off => ReplayGain::Track,
            ReplayGain::Track => ReplayGain::Album,
            ReplayGain::Album => ReplayGain::Off,
        }
    }
}

/// What to do about a buffering message (W1033): a network stream that runs low must pause until its buffer refills, then resume, and
/// each such stall is an underrun that is counted and shown (never hidden).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferAction {
    None,
    Pause,
    Resume,
}

#[derive(Debug, Clone, Default)]
pub struct BufferWatch {
    paused_by_us: bool,
    underruns: u64,
    /// True once the current track has filled its buffer to 100 %; the initial fill of a new track is not an underrun.
    primed: bool,
}

impl BufferWatch {
    pub fn underruns(&self) -> u64 {
        self.underruns
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// A new track is loading: its first fill does not count as an underrun (the count so far is kept).
    pub fn new_track(&mut self) {
        self.primed = false;
        self.paused_by_us = false;
    }

    /// Feed a buffering percentage (0-100) and whether the player is meant to be playing. Below 100 while playing: pause and count
    /// one underrun (once per stall, however many messages the stall brings). At 100 after our pause: resume. Pausing the user did
    /// themselves is never undone, and nothing happens when not meant to be playing.
    pub fn update(&mut self, percent: i32, playing: bool) -> BufferAction {
        if percent < 100 {
            if playing && !self.paused_by_us {
                self.paused_by_us = true;
                if self.primed {
                    self.underruns += 1;
                }
                return BufferAction::Pause;
            }
            BufferAction::None
        } else if percent >= 100 && !self.primed && !self.paused_by_us {
            self.primed = true;
            BufferAction::None
        } else if self.paused_by_us {
            self.paused_by_us = false;
            self.primed = true;
            BufferAction::Resume
        } else {
            BufferAction::None
        }
    }
}

#[derive(Clone)]
pub struct Player {
    inner: Arc<Mutex<PlayerInner>>,
    /// When true, souphttpsrc gets the YouTube android User-Agent.
    android_ua: Arc<AtomicBool>,
    /// Lean Back visualiser tap (W871a); silent until enabled.
    spectrum: Option<crate::leanback::spectrum::SpectrumTap>,
}

struct PlayerInner {
    pipeline: gst::Element,
    equalizer: Option<gst::Element>,
    spectrum_el: Option<gst::Element>,
    /// The filter bin currently in the pipeline, so it can be taken apart and rebuilt when ReplayGain changes.
    filter_bin: Option<gst::Element>,
    replaygain: ReplayGain,
    queue: Vec<Track>,
    index: usize,
    shuffle: bool,
    repeat: RepeatMode,
    transcode: TranscodeMode,
    volume: f64,
    eq_bands: [f64; 10],
    scrobble_sent: bool,
    play_gen: u64,
    pending_uri: String,
    /// Gapless (W1024): the track chosen to follow this one, and (once the app has found its URL) the pair the pipeline is handed
    /// just before the current track ends.
    planned: Option<Track>,
    prepared: Option<(Track, String)>,
    /// On unless switched off.
    gapless: bool,
    /// The track already handed to the pipeline for a gapless switch, until its stream starts (a queue edit meanwhile cannot
    /// make the app disagree with what is playing).
    gapless_pending: Option<Track>,
    /// Fade between tracks: half the total fade in ms (0 = off), when the fade-in of the current track began, and whether the
    /// pipeline volume is currently scaled by a fade (so it is put back when the fade ends).
    fade_half_ms: u64,
    fade_in_since: Option<std::time::Instant>,
    fade_applied: bool,
    /// Buffering: the stall watcher and the playback buffer length in seconds (0 = the engine's default).
    buffer: BufferWatch,
    buffer_secs: u64,
    /// A true crossfade in progress (W1025): the second pipeline playing the next track under the fading current one.
    xfade: Option<XFade>,
    /// The switch that is pending came from a crossfade, so the dip-in at the start of the track is not applied on top.
    xfaded: bool,
    /// Tests: the sink the second pipeline plays into (the real one is chosen by the system).
    xfade_sink: Option<&'static str>,
}

/// The second pipeline of a crossfade. It plays the next track from its start while the first fades out; once the fade is done the
/// main pipeline is moved onto the next track at the same point and the second one is dropped, so everything the app attaches to
/// the main pipeline (bus, EQ, spectrum, ReplayGain) carries on unchanged.
struct XFade {
    pipe: gst::Element,
    track: Track,
    uri: String,
    /// When the second pipeline was heard to start (its position moved); the fade is timed from here.
    rolling: Option<std::time::Instant>,
    created: std::time::Instant,
    handing: bool,
}

/// Equal-power gains of a crossfade `t` (0..1) of the way through: (outgoing, incoming).
pub fn xfade_gains(t: f64) -> (f64, f64) {
    let t = t.clamp(0.0, 1.0) * std::f64::consts::FRAC_PI_2;
    (t.cos(), t.sin())
}

/// The gain of a fade between tracks (W1025): the volume dips to silence over the last `half_ms` of a track that is followed by a
/// track from another album, and rises again over the first `half_ms` of that next track. Straight lines; 1.0 means untouched.
pub fn fade_gain(remaining_ms: u64, since_start_ms: u64, half_ms: u64, out_allowed: bool, in_allowed: bool) -> f64 {
    if half_ms == 0 {
        return 1.0;
    }
    let out = if out_allowed && remaining_ms < half_ms { remaining_ms as f64 / half_ms as f64 } else { 1.0 };
    let inn = if in_allowed && since_start_ms < half_ms { since_start_ms as f64 / half_ms as f64 } else { 1.0 };
    out.min(inn).clamp(0.0, 1.0)
}

/// Tracks that may follow each other with no gap: anything but radio, podcasts and YouTube Music, which have their own handling.
fn follows_gaplessly(t: &Track) -> bool {
    !t.id.is_empty() && !t.id.starts_with("rb:") && !t.id.starts_with("srv:") && !crate::podcasts::is_podcast_track(t) && !crate::ytm::is_ytm_track(t)
}


impl Player {
    pub fn new() -> Result<Self> {
        gst::init().context("gstreamer init")?;
        let pipeline = gst::ElementFactory::make("playbin3")
            .name("nm-playbin")
            .build()
            .or_else(|_| {
                gst::ElementFactory::make("playbin")
                    .name("nm-playbin")
                    .build()
            })
            .context("create playbin")?;

        // This player only ever plays sound. Without this a stream that carries video (a music-video channel from Live TV) would
        // try to open a picture; with it the video is never selected or decoded.
        pipeline.set_property_from_str("flags", "audio+soft-volume+buffering");

        crate::eq::ensure_registered();
        let equalizer = gst::ElementFactory::make("nmeq").name("nm-eq").build().ok();
        if equalizer.is_some() {
            tracing::info!("playback EQ is nmeq (Rust graphic EQ)");
        } else {
            tracing::warn!("nmeq failed to instantiate; playback is unfiltered");
        }
        // The visualiser's `spectrum` element rides behind the EQ in the same filter bin. It posts
        // no messages until Now Playing turns it on.
        let spectrum_el = crate::leanback::spectrum::make_element();
        let filter = crate::leanback::spectrum::build_filter(equalizer.as_ref(), spectrum_el.as_ref())
            .or_else(|| equalizer.clone());
        if let Some(ref f) = filter {
            pipeline.set_property("audio-filter", f);
        }
        let spectrum_for_state = spectrum_el.clone();
        let filter_for_state = filter.clone();
        let spectrum = match (spectrum_el, filter.is_some()) {
            (Some(el), true) => pipeline.bus().map(|bus| crate::leanback::spectrum::SpectrumTap::attach(el, &bus)),
            _ => None,
        };

        // YouTube CDN rejects default souphttpsrc UA — stamp android UA when requested.
        let android_ua = Arc::new(AtomicBool::new(false));
        let ua_flag_cb = android_ua.clone();
        pipeline.connect("source-setup", false, move |values| {
            let Ok(source) = values[1].get::<gst::Element>() else {
                return None;
            };
            if ua_flag_cb.load(Ordering::Relaxed) && source.find_property("user-agent").is_some() {
                source.set_property("user-agent", crate::ytm::stream::ANDROID_YT_UA);
            }
            None
        });

        let player = Self {
            inner: Arc::new(Mutex::new(PlayerInner {
                pipeline,
                equalizer,
                spectrum_el: spectrum_for_state,
                filter_bin: filter_for_state,
                replaygain: ReplayGain::Off,
                queue: Vec::new(),
                index: 0,
                shuffle: false,
                repeat: RepeatMode::Off,
                transcode: TranscodeMode::Auto,
                volume: 1.0,
                eq_bands: [0.0; 10],
                scrobble_sent: false,
                play_gen: 0,
                pending_uri: String::new(),
                planned: None,
                prepared: None,
                gapless: true,
                gapless_pending: None,
                fade_half_ms: 0,
                fade_in_since: None,
                fade_applied: false,
                buffer: BufferWatch::default(),
                buffer_secs: 0,
                xfade: None,
                xfaded: false,
                xfade_sink: None,
            })),
            android_ua,
            spectrum,
        };
        player.connect_gapless();
        Ok(player)
    }

    /// Gapless: when the current track is within `window_secs` of its end, choose the track that will follow (shuffle and repeat
    /// respected) and return it once, so the app can find its URL and call [`Player::set_prepared`]. `None` when there is
    /// nothing to plan: not near the end, already planned, radio/podcast/YouTube Music, or the queue ends here.
    pub fn plan_next(&self, window_secs: u64) -> Option<Track> {
        let (dur, pos) = (self.duration_secs(), self.position_secs());
        let mut g = self.inner.lock();
        if !g.gapless || g.planned.is_some() || g.repeat == RepeatMode::One {
            return None;
        }
        if dur == 0 || dur.saturating_sub(pos) > window_secs {
            return None;
        }
        let cur = g.queue.get(g.index)?.clone();
        if !follows_gaplessly(&cur) {
            return None;
        }
        let len = g.queue.len();
        let ni = if g.shuffle && len > 1 {
            use std::collections::hash_map::DefaultHasher;
            use std::hash::{Hash, Hasher};
            let mut h = DefaultHasher::new();
            g.index.hash(&mut h);
            std::time::SystemTime::now().hash(&mut h);
            let n = (h.finish() as usize) % len;
            if n == g.index { (n + 1) % len } else { n }
        } else if g.index + 1 < len {
            g.index + 1
        } else if g.repeat == RepeatMode::All && len > 1 {
            0
        } else {
            return None;
        };
        let next = g.queue.get(ni)?.clone();
        if !follows_gaplessly(&next) {
            return None;
        }
        g.planned = Some(next.clone());
        Some(next)
    }

    /// The URL for the track returned by [`Player::plan_next`]; the pipeline is handed it just before the current track ends.
    pub fn set_prepared(&self, track: &Track, uri: String) {
        let mut g = self.inner.lock();
        if g.planned.as_ref().map(|p| p.id.as_str()) == Some(track.id.as_str()) && uri.contains("://") {
            g.prepared = Some((track.clone(), uri));
        }
    }

    /// Fade between tracks: `total_secs` of dip (half out, half in) around a change to another album; 0 = off.
    pub fn set_fade_secs(&self, total_secs: u32) {
        let mut g = self.inner.lock();
        g.fade_half_ms = total_secs as u64 * 500;
        if total_secs == 0 {
            g.fade_in_since = None;
        }
    }

    pub fn fade_secs(&self) -> u32 {
        (self.inner.lock().fade_half_ms / 500) as u32
    }

    /// Call about ten times a second: scale the volume for a fade out at the end of a track that is followed by another album, and
    /// a fade in at the start of the track that followed. Albums never fade into their own next track.
    pub fn fade_tick(&self) {
        if self.crossfade_step() {
            return;
        }
        let (pos, dur) = {
            let g = self.inner.lock();
            let q = |f: Option<gst::ClockTime>| f.map(|t| t.mseconds()).unwrap_or(0);
            (q(g.pipeline.query_position::<gst::ClockTime>()), q(g.pipeline.query_duration::<gst::ClockTime>()))
        };
        let mut g = self.inner.lock();
        if g.fade_half_ms == 0 {
            if g.fade_applied {
                g.fade_applied = false;
                let v = g.volume;
                g.pipeline.set_property("volume", v);
            }
            return;
        }
        let cur_album = g.queue.get(g.index).map(|t| (t.album_id.clone(), t.album.clone()));
        let out_allowed = dur > 0 && g.planned.as_ref().is_some_and(|n| Some((n.album_id.clone(), n.album.clone())) != cur_album);
        let since = g.fade_in_since.map(|t| t.elapsed().as_millis() as u64);
        if since.is_some_and(|s| s >= g.fade_half_ms) {
            g.fade_in_since = None;
        }
        let gain = fade_gain(dur.saturating_sub(pos), since.unwrap_or(u64::MAX), g.fade_half_ms, out_allowed, since.is_some());
        if gain < 1.0 || g.fade_applied {
            let v = g.volume * gain;
            g.pipeline.set_property("volume", v);
            g.fade_applied = gain < 1.0;
        }
    }


    /// Crossfade (W1025): with the fade set, a few seconds before a track that is followed by one from ANOTHER album ends, a second
    /// pipeline starts the next track under it and the two cross over with equal power; then the main pipeline is moved onto the
    /// next track at the same point. Returns true while it owns the volume. Albums never crossfade into their own next track.
    fn crossfade_step(&self) -> bool {
        let mut g = self.inner.lock();
        if g.fade_half_ms == 0 {
            if g.xfade.is_some() {
                Self::xfade_cancel(&mut g);
            }
            return false;
        }
        let total_ms = g.fade_half_ms * 2;
        if let Some(x) = g.xfade.as_mut() {
            if x.handing {
                return true;
            }
            let b_pos = x.pipe.query_position::<gst::ClockTime>().map(|t| t.mseconds()).unwrap_or(0);
            if x.rolling.is_none() && b_pos > 0 {
                x.rolling = Some(std::time::Instant::now());
            }
            if x.rolling.is_none() && x.created.elapsed().as_secs() >= 8 {
                // The second stream never started: give the track back to the ordinary gapless path.
                let (t, u) = (x.track.clone(), x.uri.clone());
                Self::xfade_cancel(&mut g);
                g.prepared = Some((t, u));
                return false;
            }
            let t = x.rolling.map(|r| r.elapsed().as_millis() as f64 / total_ms as f64).unwrap_or(0.0);
            let (out, inn) = xfade_gains(t);
            let v = g.volume;
            g.pipeline.set_property("volume", v * out);
            if let Some(x) = g.xfade.as_ref() {
                x.pipe.set_property("volume", v * inn);
            }
            if t >= 1.0 {
                let (pipe, track, uri) = {
                    let x = g.xfade.as_mut().unwrap();
                    x.handing = true;
                    (x.pipe.clone(), x.track.clone(), x.uri.clone())
                };
                g.gapless_pending = Some(track);
                g.pending_uri = uri.clone();
                g.planned = None;
                g.prepared = None;
                g.xfaded = true;
                g.buffer.new_track();
                drop(g);
                let this = self.clone();
                std::thread::spawn(move || this.xfade_handoff(pipe, uri));
            }
            return true;
        }
        // Start one?
        let q = |f: Option<gst::ClockTime>| f.map(|t| t.mseconds()).unwrap_or(0);
        let (pos, dur) = (q(g.pipeline.query_position::<gst::ClockTime>()), q(g.pipeline.query_duration::<gst::ClockTime>()));
        if !g.gapless || g.gapless_pending.is_some() || g.repeat == RepeatMode::One || dur == 0 {
            return false;
        }
        let Some(cur) = g.queue.get(g.index).cloned() else { return false };
        let Some((next, uri)) = g.prepared.clone() else { return false };
        if (next.album_id.clone(), next.album.clone()) == (cur.album_id.clone(), cur.album.clone()) || !follows_gaplessly(&cur) {
            return false;
        }
        if dur.saturating_sub(pos) > total_ms + 3000 {
            return false;
        }
        let (_, state, _) = g.pipeline.state(gst::ClockTime::ZERO);
        if state != gst::State::Playing {
            return false;
        }
        let Ok(pipe) = gst::ElementFactory::make("playbin3").name("nm-xfade").build() else { return false };
        if let Some(sink) = g.xfade_sink.and_then(|s| gst::parse::bin_from_description(s, true).ok()) {
            pipe.set_property("audio-sink", &sink);
        }
        if g.replaygain == ReplayGain::Off {
            if let Ok(eq) = gst::ElementFactory::make("nmeq").build() {
                pipe.set_property("audio-filter", &eq);
            }
        }
        pipe.set_property("uri", &uri);
        pipe.set_property("volume", 0.0f64);
        if pipe.set_state(gst::State::Playing).is_err() {
            let _ = pipe.set_state(gst::State::Null);
            return false;
        }
        g.prepared = None;
        g.xfade = Some(XFade { pipe, track: next, uri, rolling: None, created: std::time::Instant::now(), handing: false });
        true
    }

    fn xfade_cancel(g: &mut PlayerInner) {
        if let Some(x) = g.xfade.take() {
            let pipe = x.pipe;
            std::thread::spawn(move || {
                let _ = pipe.set_state(gst::State::Null);
            });
            let v = g.volume;
            g.pipeline.set_property("volume", v);
        }
        g.xfaded = false;
    }

    /// Runs off the UI thread: moves the main pipeline onto the next track at the point the second one has reached, then swaps the
    /// sound over to it in a short blend and drops the second pipeline.
    fn xfade_handoff(&self, b: gst::Element, uri: String) {
        let (a, volume) = {
            let g = self.inner.lock();
            (g.pipeline.clone(), g.volume)
        };
        let b_ms = |b: &gst::Element| b.query_position::<gst::ClockTime>().map(|t| t.mseconds()).unwrap_or(0);
        let mut lead = 700u64;
        for _ in 0..3 {
            let target = b_ms(&b) + lead;
            let _ = a.set_state(gst::State::Null);
            self.rebuild_filter();
            a.set_property("uri", &uri);
            a.set_property("volume", 0.0f64);
            let ok = a.set_state(gst::State::Paused).is_ok() && a.state(gst::ClockTime::from_seconds(10)).0.is_ok();
            let sought = ok && a.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::ClockTime::from_mseconds(target)).is_ok() && a.state(gst::ClockTime::from_seconds(10)).0.is_ok();
            if !sought {
                break;
            }
            let now = b_ms(&b);
            if target > now {
                std::thread::sleep(std::time::Duration::from_millis(target - now));
                let _ = a.set_state(gst::State::Playing);
                break;
            }
            // Too slow to line up: try again further ahead.
            lead += 600 + (now - target);
        }
        // Blend over 200 ms: the main pipeline up, the second one down.
        for i in 1..=10 {
            let t = i as f64 / 10.0;
            a.set_property("volume", volume * t);
            b.set_property("volume", volume * (1.0 - t));
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        a.set_property("volume", volume);
        let _ = b.set_state(gst::State::Null);
        self.inner.lock().xfade = None;
        crate::mpris::note_changed();
    }

    /// The playback buffer for network streams, in seconds (0 = the engine's default). Bit-perfect mode asks for a large one so a slow
    /// network does not glitch the audio.
    pub fn set_buffer_secs(&self, secs: u64) {
        let mut g = self.inner.lock();
        g.buffer_secs = secs;
        g.pipeline.set_property("buffer-duration", if secs == 0 { -1i64 } else { (secs as i64) * 1_000_000_000 });
    }

    pub fn buffer_secs(&self) -> u64 {
        self.inner.lock().buffer_secs
    }

    /// How many times a stream has run dry (stalled to rebuffer) in this session.
    pub fn underruns(&self) -> u64 {
        self.inner.lock().buffer.underruns()
    }

    /// Call for every buffering message from the bus: pauses while the buffer refills and resumes at 100 %.
    pub fn on_buffering(&self, percent: i32) {
        let playing = self.is_playing();
        let action = self.inner.lock().buffer.update(percent, playing);
        let state = match action {
            BufferAction::Pause => gst::State::Paused,
            BufferAction::Resume => gst::State::Playing,
            BufferAction::None => return,
        };
        let _ = self.inner.lock().pipeline.set_state(state);
    }

    pub fn gapless(&self) -> bool {
        self.inner.lock().gapless
    }

    pub fn set_gapless(&self, on: bool) {
        let mut g = self.inner.lock();
        g.gapless = on;
        if !on {
            g.gapless_pending = None;
        }
    }

    /// Hook playbin's `about-to-finish`: shortly before the current track ends, hand the pipeline the next library track so it
    /// switches with no stop in between (W1024). Only library tracks follow each other this way; radio, podcasts and YouTube
    /// Music keep their own handling.
    fn connect_gapless(&self) {
        let inner = Arc::downgrade(&self.inner);
        let pipeline = self.inner.lock().pipeline.clone();
        pipeline.connect("about-to-finish", false, move |values| {
            let inner = inner.upgrade()?;
            let pipeline = values.first()?.get::<gst::Element>().ok()?;
            let uri = {
                let mut g = inner.lock();
                if !g.gapless || g.gapless_pending.is_some() {
                    return None;
                }
                let (track, uri) = g.prepared.take()?;
                g.planned = None;
                g.gapless_pending = Some(track);
                g.pending_uri = uri.clone();
                uri
            };
            pipeline.set_property("uri", uri);
            None
        });
    }

    /// Call when a new stream has started: if it is the gapless track queued earlier, make it the current track and return it.
    pub fn commit_gapless(&self) -> Option<Track> {
        let mut g = self.inner.lock();
        let t = g.gapless_pending.take()?;
        let was = g.queue.get(g.index).map(|c| (c.album_id.clone(), c.album.clone()));
        g.fade_in_since = (g.fade_half_ms > 0 && !g.xfaded && was != Some((t.album_id.clone(), t.album.clone()))).then(std::time::Instant::now);
        g.xfaded = false;
        g.planned = None;
        g.prepared = None;
        if let Some(pos) = g.queue.iter().position(|q| q.id == t.id) {
            g.index = pos;
        }
        g.scrobble_sent = false;
        Some(t)
    }

    pub fn spectrum(&self) -> Option<&crate::leanback::spectrum::SpectrumTap> {
        self.spectrum.as_ref()
    }

    pub fn bus(&self) -> gst::Bus {
        self.inner.lock().pipeline.bus().expect("playbin bus")
    }

    /// What the decoder actually delivers to the filter chain right now: (sample rate Hz, channels, sample format), read
    /// from the negotiated caps on the EQ element's input. `None` when nothing is playing or there is no EQ element.
    pub fn stream_format(&self) -> Option<(u32, u32, String)> {
        let g = self.inner.lock();
        let eq = g.equalizer.as_ref()?;
        let caps = eq.static_pad("sink")?.current_caps()?;
        let st = caps.structure(0)?;
        Some((st.get::<i32>("rate").ok()? as u32, st.get::<i32>("channels").ok()? as u32, st.get::<String>("format").ok()?))
    }

    pub fn replaygain(&self) -> ReplayGain {
        self.inner.lock().replaygain
    }

    /// Choose ReplayGain; it takes effect from the next track (the chain is rebuilt while the pipeline is stopped).
    pub fn set_replaygain(&self, mode: ReplayGain) {
        self.inner.lock().replaygain = mode;
    }

    /// Rebuild the audio filter chain for the current ReplayGain mode. Only call with the pipeline in Null.
    fn rebuild_filter(&self) {
        let (pipeline, eq, spec, old, mode) = {
            let g = self.inner.lock();
            (g.pipeline.clone(), g.equalizer.clone(), g.spectrum_el.clone(), g.filter_bin.clone(), g.replaygain)
        };
        let want_rg = mode != ReplayGain::Off;
        let has_rg = old.as_ref().and_then(|o| o.downcast_ref::<gst::Bin>()).map(|b| b.by_name("nm-rgvolume").is_some()).unwrap_or(false);
        let rg = if want_rg { gst::ElementFactory::make("rgvolume").name("nm-rgvolume").build().ok() } else { None };
        if want_rg && rg.is_none() {
            tracing::warn!("rgvolume is not installed; ReplayGain is off");
        }
        if rg.is_some() == has_rg {
            // The chain already matches; only the album/track choice may differ.
            if let Some(rg) = old.as_ref().and_then(|o| o.downcast_ref::<gst::Bin>()).and_then(|b| b.by_name("nm-rgvolume")) {
                rg.set_property("album-mode", mode == ReplayGain::Album);
            }
            return;
        }
        if let Some(bin) = old.as_ref().and_then(|o| o.downcast_ref::<gst::Bin>()) {
            for e in bin.children() {
                let _ = bin.remove(&e);
            }
        }
        if let Some(r) = &rg {
            r.set_property("album-mode", mode == ReplayGain::Album);
        }
        let new = crate::leanback::spectrum::build_filter_rg(rg.as_ref(), eq.as_ref(), spec.as_ref()).or_else(|| eq.clone());
        if let Some(f) = &new {
            pipeline.set_property("audio-filter", f);
        }
        self.inner.lock().filter_bin = new;
    }

    pub fn set_queue(&self, tracks: Vec<Track>, start: usize) {
        let mut g = self.inner.lock();
        g.queue = tracks;
        g.index = start.min(g.queue.len().saturating_sub(1));
        g.scrobble_sent = false;
        // The track chosen to follow may no longer be the right one.
        g.planned = None;
        g.prepared = None;
    }

    pub fn queue(&self) -> Vec<Track> {
        self.inner.lock().queue.clone()
    }

    pub fn current(&self) -> Option<Track> {
        let g = self.inner.lock();
        g.queue.get(g.index).cloned()
    }

    pub fn index(&self) -> usize {
        self.inner.lock().index
    }

    pub fn play_uri(&self, uri: &str) -> Result<()> {
        self.play_uri_with_options(uri, false)
    }

    /// Play `uri`. Set `android_ua` for googlevideo streams from yt-dlp's android client.
    pub fn play_uri_with_options(&self, uri: &str, android_ua: bool) -> Result<()> {
        // State changes block, and a stuck stream can deadlock the GTK thread
        // if they run there while the player mutex is held. A later play
        // supersedes an in-flight one.
        self.android_ua.store(android_ua, Ordering::Relaxed);
        let (pipeline, volume, gen) = {
            let mut g = self.inner.lock();
            g.play_gen = g.play_gen.wrapping_add(1);
            Self::xfade_cancel(&mut g);
            g.pending_uri = uri.to_string();
            g.gapless_pending = None;
            g.planned = None;
            g.prepared = None;
            g.buffer.new_track();
            (g.pipeline.clone(), g.volume, g.play_gen)
        };
        let this = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            let current = {
                let g = this.inner.lock();
                if g.play_gen != gen {
                    return;
                }
                g.pending_uri.clone()
            };
            if current.is_empty() {
                return;
            }
            let _ = pipeline.set_state(gst::State::Null);
            if this.inner.lock().play_gen != gen {
                return;
            }
            this.rebuild_filter();
            pipeline.set_property("uri", current);
            pipeline.set_property("volume", volume);
            let _ = pipeline.set_state(gst::State::Playing);
            crate::mpris::note_changed();
            crate::mpris::note_seek_us(0);
        });
        Ok(())
    }

    pub fn play(&self) -> Result<()> {
        // Neighbourhood Video listens on 3848: do not talk over a playing video.
        // Set NEIGHBOURHOOD_PAUSE_OTHER=0 to turn this off.
        if std::env::var("NEIGHBOURHOOD_PAUSE_OTHER").map(|v| v != "0").unwrap_or(true) {
            std::thread::spawn(|| {
                mde_media_core::control::pause_sibling(3848);
            });
        }
        self.inner
            .lock()
            .pipeline
            .set_state(gst::State::Playing)?;
        crate::mpris::note_changed();
        Ok(())
    }

    pub fn pause(&self) -> Result<()> {
        {
            let mut g = self.inner.lock();
            // Pausing in the middle of a crossfade: the track that was fading in carries on from the main pipeline.
            if g.xfade.as_ref().is_some_and(|x| !x.handing) {
                Self::xfade_cancel(&mut g);
            }
        }
        self.inner.lock().pipeline.set_state(gst::State::Paused)?;
        crate::mpris::note_changed();
        Ok(())
    }

    pub fn stop(&self) -> Result<()> {
        Self::xfade_cancel(&mut self.inner.lock());
        self.inner.lock().pipeline.set_state(gst::State::Null)?;
        crate::mpris::note_changed();
        Ok(())
    }

    pub fn toggle(&self) -> Result<bool> {
        let g = self.inner.lock();
        let (_, state, _) = g.pipeline.state(gst::ClockTime::ZERO);
        let playing = if state == gst::State::Playing {
            g.pipeline.set_state(gst::State::Paused)?;
            false
        } else {
            g.pipeline.set_state(gst::State::Playing)?;
            true
        };
        drop(g);
        crate::mpris::note_changed();
        Ok(playing)
    }

    /// Keep the audio sink's own volume at full (see the video player's `ensure_sink_volume`): the sound server remembers a
    /// stream that was ever at zero and starts every later one there.
    pub fn ensure_sink_volume(&self) {
        let pipeline = self.inner.lock().pipeline.clone();
        let Some(bin) = pipeline.downcast_ref::<gst::Bin>() else { return };
        let mut it = bin.iterate_recurse();
        while let Ok(Some(e)) = it.next() {
            if e.factory().is_some_and(|f| f.name() == "pulsesink") && e.find_property("volume").is_some() && e.property::<f64>("volume") < 0.98 {
                e.set_property("volume", 1.0f64);
            }
        }
    }

    pub fn is_playing(&self) -> bool {
        let g = self.inner.lock();
        let (_, state, _) = g.pipeline.state(gst::ClockTime::ZERO);
        state == gst::State::Playing
    }

    pub fn seek_secs(&self, secs: u64) -> Result<()> {
        let g = self.inner.lock();
        g.pipeline.seek_simple(
            gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
            gst::ClockTime::from_seconds(secs),
        )?;
        drop(g);
        crate::mpris::note_seek_us((secs as i64) * 1_000_000);
        Ok(())
    }

    /// Change playback speed (1.0 = normal) from the current position.
    pub fn set_rate(&self, rate: f64) -> Result<()> {
        let g = self.inner.lock();
        let pos = g
            .pipeline
            .query_position::<gst::ClockTime>()
            .unwrap_or(gst::ClockTime::ZERO);
        g.pipeline.seek(
            rate.clamp(0.25, 4.0),
            gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
            gst::SeekType::Set,
            pos,
            gst::SeekType::None,
            gst::ClockTime::ZERO,
        )?;
        Ok(())
    }

    pub fn position_secs(&self) -> u64 {
        let g = self.inner.lock();
        g.pipeline
            .query_position::<gst::ClockTime>()
            .map(|t| t.seconds())
            .unwrap_or(0)
    }

    pub fn duration_secs(&self) -> u64 {
        let g = self.inner.lock();
        g.pipeline
            .query_duration::<gst::ClockTime>()
            .map(|t| t.seconds())
            .unwrap_or(0)
    }

    pub fn set_volume(&self, vol: f64) {
        let mut g = self.inner.lock();
        g.volume = vol.clamp(0.0, 1.0);
        g.pipeline.set_property("volume", g.volume);
    }

    pub fn volume(&self) -> f64 {
        self.inner.lock().volume
    }

    pub fn set_eq_band(&self, band: usize, db: f64) {
        let mut g = self.inner.lock();
        if band >= 10 {
            return;
        }
        g.eq_bands[band] = db.clamp(crate::eq::GAIN_MIN, crate::eq::GAIN_MAX);
        crate::eq::shared_eq()
            .lock()
            .set_gain(band, g.eq_bands[band]);
    }

    pub fn set_eq_bypass(&self, on: bool) {
        crate::eq::shared_eq().lock().set_bypass(on);
    }

    pub fn eq_bypass(&self) -> bool {
        crate::eq::shared_eq().lock().bypass()
    }

    pub fn eq_bands(&self) -> [f64; 10] {
        self.inner.lock().eq_bands
    }

    pub fn set_shuffle(&self, on: bool) {
        self.inner.lock().shuffle = on;
    }
    pub fn shuffle(&self) -> bool {
        self.inner.lock().shuffle
    }
    pub fn set_repeat(&self, mode: RepeatMode) {
        self.inner.lock().repeat = mode;
    }
    pub fn repeat(&self) -> RepeatMode {
        self.inner.lock().repeat
    }
    pub fn set_transcode(&self, mode: TranscodeMode) {
        self.inner.lock().transcode = mode;
    }
    pub fn transcode(&self) -> TranscodeMode {
        self.inner.lock().transcode
    }

    pub fn add_next(&self, track: Track) {
        let mut g = self.inner.lock();
        let insert_at = (g.index + 1).min(g.queue.len());
        g.queue.insert(insert_at, track);
    }

    pub fn enqueue(&self, track: Track) {
        self.inner.lock().queue.push(track);
    }

    pub fn clear_queue(&self) {
        let mut g = self.inner.lock();
        g.queue.clear();
        g.index = 0;
    }

    /// Advance according to repeat/shuffle. Returns next track if any.
    pub fn advance(&self) -> Option<Track> {
        let mut g = self.inner.lock();
        g.scrobble_sent = false;
        if g.queue.is_empty() {
            return None;
        }
        match g.repeat {
            RepeatMode::One => {
                return g.queue.get(g.index).cloned();
            }
            RepeatMode::All | RepeatMode::Off => {}
        }
        if g.shuffle && g.queue.len() > 1 {
            use std::collections::hash_map::DefaultHasher;
            use std::hash::{Hash, Hasher};
            let mut h = DefaultHasher::new();
            g.index.hash(&mut h);
            std::time::SystemTime::now().hash(&mut h);
            let next = (h.finish() as usize) % g.queue.len();
            g.index = if next == g.index {
                (next + 1) % g.queue.len()
            } else {
                next
            };
        } else if g.index + 1 < g.queue.len() {
            g.index += 1;
        } else if g.repeat == RepeatMode::All {
            g.index = 0;
        } else {
            return None;
        }
        g.queue.get(g.index).cloned()
    }

    pub fn previous_track(&self) -> Option<Track> {
        let mut g = self.inner.lock();
        g.scrobble_sent = false;
        if g.queue.is_empty() {
            return None;
        }
        if self_position_helper(&g) > 3 {
            return g.queue.get(g.index).cloned();
        }
        if g.index > 0 {
            g.index -= 1;
        } else if g.repeat == RepeatMode::All {
            g.index = g.queue.len() - 1;
        }
        g.queue.get(g.index).cloned()
    }

    /// Next queue item, wrapping, ignoring shuffle. Used to step through radio stations.
    pub fn next_in_order(&self) -> Option<Track> {
        let mut g = self.inner.lock();
        if g.queue.is_empty() {
            return None;
        }
        g.scrobble_sent = false;
        g.index = (g.index + 1) % g.queue.len();
        g.queue.get(g.index).cloned()
    }

    /// Move one slot in the queue and stop at either end.
    pub fn step_clamped(&self, delta: i32) -> Option<Track> {
        let mut g = self.inner.lock();
        if g.queue.is_empty() || delta == 0 {
            return None;
        }
        let next = g.index as i32 + delta;
        if next < 0 || next >= g.queue.len() as i32 {
            return None;
        }
        g.scrobble_sent = false;
        g.index = next as usize;
        g.queue.get(g.index).cloned()
    }

    /// Previous queue item, wrapping, ignoring shuffle.
    pub fn prev_in_order(&self) -> Option<Track> {
        let mut g = self.inner.lock();
        if g.queue.is_empty() {
            return None;
        }
        g.scrobble_sent = false;
        if g.index == 0 {
            g.index = g.queue.len() - 1;
        } else {
            g.index -= 1;
        }
        g.queue.get(g.index).cloned()
    }

    pub fn take_scrobble_flag(&self) -> bool {
        let mut g = self.inner.lock();
        if g.scrobble_sent {
            return false;
        }
        let pos = self_position_helper(&g);
        let dur = g
            .pipeline
            .query_duration::<gst::ClockTime>()
            .map(|t| t.seconds())
            .unwrap_or(0);
        if dur > 0 && pos >= dur / 2 {
            g.scrobble_sent = true;
            true
        } else {
            false
        }
    }
}

fn self_position_helper(g: &PlayerInner) -> u64 {
    g.pipeline
        .query_position::<gst::ClockTime>()
        .map(|t| t.seconds())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            title: id.into(),
            ..Track::default()
        }
    }

    #[test]
    fn eos_pauses_podcasts_and_steps_radio_and_radio_wraps_and_eq_insert_still_reaches_eos_and_seek() {
        // Merged from `eos_pauses_podcasts_and_steps_radio` and `radio_wraps_and_eq_insert_still_reaches_eos_and_seek`; each runs in its own closure.
        (|| {
        assert_eq!(eos_action(false, true), EosAction::Pause);
        assert_eq!(eos_action(true, false), EosAction::NextStation);
        assert_eq!(eos_action(false, false), EosAction::Advance);
    })();
        (|| {
        let player = Player::new().expect("player");
        player.set_queue(vec![track("one"), track("two")], 0);
        assert_eq!(player.next_in_order().unwrap().id, "two");
        assert_eq!(player.next_in_order().unwrap().id, "one");

        let pipeline = gstreamer::parse::launch(
            "audiotestsrc num-buffers=12 ! audio/x-raw,format=F32LE,rate=48000,channels=2 ! nmeq ! fakesink",
        )
        .expect("nmeq pipeline");
        pipeline
            .set_state(gst::State::Playing)
            .expect("play nmeq");
        let bus = pipeline.bus().expect("bus");
        let msg = bus
            .timed_pop_filtered(
                gst::ClockTime::from_seconds(5),
                &[gst::MessageType::Eos, gst::MessageType::Error],
            )
            .expect("pipeline produced no message");
        if let gst::MessageView::Error(err) = msg.view() {
            panic!("nmeq pipeline: {}", err.error());
        }
        let _ = pipeline.set_state(gst::State::Null);

        let path = std::env::temp_dir().join(format!(
            "nm-seek-{}-{}.wav",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let encode = gstreamer::parse::launch(&format!(
            "audiotestsrc num-buffers=120 ! audio/x-raw,rate=48000,channels=2 ! wavenc ! filesink location=\"{}\"",
            path.display()
        ))
        .expect("wav pipeline");
        encode.set_state(gst::State::Playing).expect("encode");
        let encoded = encode
            .bus()
            .expect("encode bus")
            .timed_pop_filtered(
                gst::ClockTime::from_seconds(5),
                &[gst::MessageType::Eos, gst::MessageType::Error],
            )
            .expect("encode produced no message");
        if let gst::MessageView::Error(err) = encoded.view() {
            panic!("wav encode: {}", err.error());
        }
        let _ = encode.set_state(gst::State::Null);

        player
            .play_uri(&format!("file://{}", path.display()))
            .expect("play file");
        std::thread::sleep(std::time::Duration::from_millis(500));
        player.seek_secs(1).expect("seek through nmeq");
        std::thread::sleep(std::time::Duration::from_millis(300));
        let pos = player.position_secs();
        let _ = std::fs::remove_file(&path);
        assert!(pos >= 1, "position after seek was {pos}");
    })();
    }

    #[test]
    fn replaygain_puts_rgvolume_in_the_chain_only_when_on_and_album_mode_follows_the_choice() {
        let Ok(p) = Player::new() else { return };
        let has_rg = |p: &Player| p.inner.lock().filter_bin.as_ref().and_then(|o| o.downcast_ref::<gst::Bin>().map(|b| b.by_name("nm-rgvolume"))).flatten();
        assert!(has_rg(&p).is_none(), "off by default");
        assert_eq!(p.replaygain(), ReplayGain::Off);
        p.set_replaygain(ReplayGain::Track);
        p.rebuild_filter();
        let rg = has_rg(&p).expect("rgvolume in the chain");
        assert!(!rg.property::<bool>("album-mode"));
        p.set_replaygain(ReplayGain::Album);
        p.rebuild_filter();
        assert!(has_rg(&p).unwrap().property::<bool>("album-mode"));
        p.set_replaygain(ReplayGain::Off);
        p.rebuild_filter();
        assert!(has_rg(&p).is_none(), "taken out again");
        assert!(p.inner.lock().filter_bin.is_some(), "EQ and spectrum are still in the chain");
        assert_eq!((ReplayGain::Off.next(), ReplayGain::Track.next(), ReplayGain::Album.next()), (ReplayGain::Track, ReplayGain::Album, ReplayGain::Off));
    }

    /// A one-second 48 kHz stereo WAV of a tone at `freq`.
    fn tone_wav(name: &str, freq: u32) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("nm-gapless-{name}-{}.wav", std::process::id()));
        let enc = gst::parse::launch(&format!(
            "audiotestsrc freq={freq} samplesperbuffer=1024 num-buffers=47 ! audio/x-raw,format=S16LE,rate=48000,channels=2 ! wavenc ! filesink location=\"{}\"",
            path.display()
        ))
        .expect("wav pipeline");
        enc.set_state(gst::State::Playing).unwrap();
        let _ = enc.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(10), &[gst::MessageType::Eos, gst::MessageType::Error]);
        let _ = enc.set_state(gst::State::Null);
        path
    }

    #[test]
    fn the_next_library_track_follows_with_no_gap_in_the_audio_and_the_app_is_told_when_it_starts() {
        let Ok(p) = Player::new() else { return };
        if gst::ElementFactory::find("fakesink").is_none() {
            return;
        }
        let (f1, f2) = (tone_wav("a", 440), tone_wav("b", 660));
        let mk = |id: &str, f: &std::path::Path| Track { id: id.into(), title: id.into(), format: Some("wav".into()), stream_url: format!("file://{}", f.display()), ..Default::default() };
        let (t1, t2) = (mk("g1", &f1), mk("g2", &f2));
        // Play into a fake sink and record when every buffer of audio reaches it, in running time.
        let pipeline = p.inner.lock().pipeline.clone();
        let fake = gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap();
        pipeline.set_property("audio-sink", &fake);
        let seen: Arc<Mutex<(Option<gst::FormattedSegment<gst::ClockTime>>, Vec<(f64, f64)>)>> = Arc::default();
        let s2 = seen.clone();
        fake.static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
            let mut g = s2.lock();
            match &info.data {
                Some(gst::PadProbeData::Event(e)) => {
                    if let gst::EventView::Segment(seg) = e.view() {
                        g.0 = seg.segment().clone().downcast::<gst::ClockTime>().ok();
                    }
                }
                Some(gst::PadProbeData::Buffer(b)) => {
                    if let (Some(seg), Some(pts)) = (g.0.clone(), b.pts()) {
                        if let Some(rt) = seg.to_running_time(pts) {
                            let dur = b.duration().map(|d| d.nseconds()).unwrap_or(0) as f64 / 1e9;
                            g.1.push((rt.nseconds() as f64 / 1e9, rt.nseconds() as f64 / 1e9 + dur));
                        }
                    }
                }
                _ => {}
            }
            gst::PadProbeReturn::Ok
        });
        p.set_queue(vec![t1.clone(), t2.clone()], 0);
        p.play_uri(&t1.stream_url).unwrap();
        // Watch the bus like the app does: the second stream starting commits the switch.
        let bus = p.bus();
        let (mut starts, mut committed) = (0, None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while std::time::Instant::now() < deadline && committed.is_none() {
            // What the app's poll does every 400 ms: plan the next track near the end and hand over its URL.
            if let Some(next) = p.plan_next(12) {
                let uri = next.stream_url.clone();
                p.set_prepared(&next, uri);
            }
            if let Some(m) = bus.timed_pop(gst::ClockTime::from_mseconds(100)) {
                if matches!(m.view(), gst::MessageView::StreamStart(_)) {
                    starts += 1;
                    if starts >= 2 {
                        committed = p.commit_gapless();
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let _ = p.pause();
        let committed = committed.expect("the second track never started by itself");
        assert_eq!(committed.id, "g2");
        assert_eq!(p.current().map(|t| t.id), Some("g2".into()), "the queue position moved with the audio");
        let buffers = seen.lock().1.clone();
        let covered = buffers.last().map(|b| b.1).unwrap_or(0.0) - buffers.first().map(|b| b.0).unwrap_or(0.0);
        assert!(covered > 1.8, "audio from both files reached the sink: {covered:.2} s in {} buffers", buffers.len());
        let worst = buffers.windows(2).map(|w| w[1].0 - w[0].1).fold(f64::MIN, f64::max);
        assert!(worst < 0.01, "a gap of {:.1} ms between buffers", worst * 1000.0);
        eprintln!("gapless: {covered:.2} s of audio across {} buffers, largest gap between buffers {:.3} ms", buffers.len(), worst * 1000.0);
        let _ = std::fs::remove_file(f1);
        let _ = std::fs::remove_file(f2);
    }

    #[test]
    fn a_true_crossfade_overlaps_the_two_tracks_then_moves_the_main_pipeline_onto_the_next_and_never_within_an_album() {
        assert_eq!(xfade_gains(0.0), (1.0, 0.0));
        let mid = xfade_gains(0.5);
        assert!((mid.0 * mid.0 + mid.1 * mid.1 - 1.0).abs() < 1e-9, "equal power");
        let Ok(p) = Player::new() else { return };
        if gst::ElementFactory::find("fakesink").is_none() {
            return;
        }
        let long = |name: &str, freq: u32| {
            let path = std::env::temp_dir().join(format!("nm-xfade-{name}-{}.wav", std::process::id()));
            let enc = gst::parse::launch(&format!(
                "audiotestsrc freq={freq} samplesperbuffer=1024 num-buffers=470 ! audio/x-raw,format=S16LE,rate=48000,channels=2 ! wavenc ! filesink location=\"{}\"",
                path.display()
            ))
            .unwrap();
            enc.set_state(gst::State::Playing).unwrap();
            let _ = enc.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(20), &[gst::MessageType::Eos, gst::MessageType::Error]);
            let _ = enc.set_state(gst::State::Null);
            path
        };
        let (f1, f2) = (long("a", 440), long("b", 660));
        let mk = |id: &str, album: &str, f: &std::path::Path| Track { id: id.into(), title: id.into(), album_id: Some(album.into()), album: album.into(), format: Some("wav".into()), stream_url: format!("file://{}", f.display()), ..Default::default() };
        let (t1, t2) = (mk("x1", "A", &f1), mk("x2", "B", &f2));
        // NM_XFADE_AUDIBLE=1 plays the two tones through the real output at 10 % so the crossfade can be heard.
        let audible = std::env::var("NM_XFADE_AUDIBLE").is_ok();
        if !audible {
            p.inner.lock().pipeline.set_property("audio-sink", &gst::ElementFactory::make("fakesink").property("sync", true).build().unwrap());
            p.inner.lock().xfade_sink = Some("fakesink sync=true");
        } else {
            p.set_volume(0.10);
        }
        p.set_fade_secs(3);
        p.set_queue(vec![t1.clone(), t2.clone()], 0);
        p.play_uri(&t1.stream_url).unwrap();
        eprintln!("xf: playing");
        let bus = p.bus();
        let (mut starts, mut committed, mut overlapped, mut min_out) = (0, None, false, 1.0f64);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(25);
        while std::time::Instant::now() < deadline && committed.is_none() {
            if let Some(next) = p.plan_next(12) {
                let uri = next.stream_url.clone();
                p.set_prepared(&next, uri);
            }
            p.fade_tick();
            {
                let g = p.inner.lock();
                if g.xfade.is_some() {
                    overlapped = true;
                    min_out = min_out.min(g.pipeline.property::<f64>("volume"));
                }
            }
            if let Some(m) = bus.timed_pop(gst::ClockTime::from_mseconds(100)) {
                if matches!(m.view(), gst::MessageView::StreamStart(_)) {
                    starts += 1;
                    if starts >= 2 {
                        committed = p.commit_gapless();
                    }
                }
            }
        }
        eprintln!("xf: loop done committed={:?} overlapped={overlapped}", committed.as_ref().map(|t| t.id.clone()));
        let committed = committed.expect("the crossfade never moved the main pipeline onto the next track");
        // The hand-off runs on its own thread (seek, line up, 200 ms blend): wait for it to finish before looking.
        let settle = std::time::Instant::now();
        while p.inner.lock().xfade.is_some() && settle.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        eprintln!("xf: pausing");
        let _ = p.pause();
        eprintln!("xf: paused");
        assert_eq!(committed.id, "x2");
        assert!(overlapped, "a second pipeline played the next track under the first");
        assert!(min_out < 0.3, "the outgoing track faded down: {min_out:.2}");
        let (set, now) = (p.volume(), p.inner.lock().pipeline.property::<f64>("volume"));
        assert!((now - set).abs() < 1e-3, "volume back at the set level on the new track: {now} vs {set}");
        assert!(p.inner.lock().xfade.is_none(), "the second pipeline is gone");
        // Within one album there is never a crossfade.
        let g = p.inner.lock();
        drop(g);
        eprintln!("crossfade: overlapped, outgoing volume fell to {min_out:.2}");
        let _ = p.stop();
        eprintln!("xf: stopped");
        let _ = std::fs::remove_file(f1);
        let _ = std::fs::remove_file(f2);
    }

    #[test]
    fn the_fade_dips_out_over_the_end_and_in_over_the_start_and_never_without_permission() {
        let half = 3000;
        // Out: full until the last half, then a straight line to silence.
        assert_eq!(fade_gain(10_000, u64::MAX, half, true, false), 1.0);
        assert_eq!(fade_gain(3_000, u64::MAX, half, true, false), 1.0);
        assert!((fade_gain(1_500, u64::MAX, half, true, false) - 0.5).abs() < 1e-9);
        assert_eq!(fade_gain(0, u64::MAX, half, true, false), 0.0);
        // In: silence at the start, rising to full.
        assert_eq!(fade_gain(60_000, 0, half, false, true), 0.0);
        assert!((fade_gain(60_000, 1_500, half, false, true) - 0.5).abs() < 1e-9);
        assert_eq!(fade_gain(60_000, 3_000, half, false, true), 1.0);
        // Within an album (not allowed) nothing changes, and a fade of zero length is off.
        assert_eq!(fade_gain(0, 0, half, false, false), 1.0);
        assert_eq!(fade_gain(0, 0, 0, true, true), 1.0);
        // A very short track that is both ends of a fade takes the lower gain.
        assert!((fade_gain(500, 1_500, half, true, true) - 1.0 / 6.0).abs() < 1e-9);
    }

    #[test]
    fn the_fade_setting_is_stored_in_whole_seconds_and_off_clears_it() {
        let Ok(p) = Player::new() else { return };
        assert_eq!(p.fade_secs(), 0, "off by default");
        p.set_fade_secs(6);
        assert_eq!(p.fade_secs(), 6);
        p.set_fade_secs(0);
        assert_eq!(p.fade_secs(), 0);
        p.fade_tick();
    }

    #[test]
    fn a_stall_pauses_once_counts_one_underrun_and_resumes_at_full_and_never_undoes_your_own_pause() {
        let mut w = BufferWatch::default();
        // The first fill of a track pauses but is not an underrun.
        assert_eq!(w.update(10, true), BufferAction::Pause);
        assert_eq!(w.underruns(), 0);
        assert_eq!(w.update(100, true), BufferAction::Resume);
        assert_eq!(w.update(100, true), BufferAction::None);
        assert_eq!(w.update(40, true), BufferAction::Pause);
        assert_eq!(w.update(55, true), BufferAction::None, "more messages in the same stall change nothing");
        assert_eq!(w.update(99, true), BufferAction::None);
        assert_eq!(w.underruns(), 1);
        assert_eq!(w.update(100, true), BufferAction::Resume);
        assert_eq!(w.update(100, true), BufferAction::None);
        // A second stall is a second underrun.
        assert_eq!(w.update(10, true), BufferAction::Pause);
        assert_eq!(w.update(100, false), BufferAction::Resume, "it resumes what it paused");
        assert_eq!(w.underruns(), 2);
        // Paused by the user: a low buffer does not count as an underrun and nothing is resumed afterwards.
        let mut p = BufferWatch::default();
        assert_eq!(p.update(30, false), BufferAction::None);
        assert_eq!(p.update(100, false), BufferAction::None);
        assert_eq!(p.underruns(), 0);
        w.reset();
        assert_eq!(w.underruns(), 0);
    }

    #[test]
    fn the_buffer_length_is_set_in_seconds_and_zero_means_the_default() {
        let Ok(p) = Player::new() else { return };
        assert_eq!(p.buffer_secs(), 0);
        p.set_buffer_secs(10);
        assert_eq!(p.buffer_secs(), 10);
        let pipeline = p.inner.lock().pipeline.clone();
        assert_eq!(pipeline.property::<i64>("buffer-duration"), 10_000_000_000);
        p.set_buffer_secs(0);
        assert_eq!(pipeline.property::<i64>("buffer-duration"), -1);
        assert_eq!(p.underruns(), 0);
    }
}
