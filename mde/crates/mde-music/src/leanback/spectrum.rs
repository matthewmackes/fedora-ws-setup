//! Visualiser (W871a): GStreamer `spectrum` bars. The element is part of the playback chain but
//! posts nothing until Now Playing asks, so it costs nothing elsewhere. Bars are throttled to
//! 30 fps and switched off under Reduce motion (GTK `gtk-enable-animations` = false).

use gstreamer as gst;
use gstreamer::prelude::*;
use parking_lot::Mutex;
use std::sync::Arc;

pub const BANDS: usize = 32;
pub const MAX_FPS: u64 = 30;
/// Minimum milliseconds between redraws.
/// Rounded up so the rate never exceeds `MAX_FPS` (1000 / 30 = 33 ms would allow 31 frames a second).
pub const MIN_FRAME_MS: u64 = 1000_u64.div_ceil(MAX_FPS);
const FLOOR_DB: f32 = -80.0;

/// dB (FLOOR..0) to 0.0..1.0.
pub fn db_to_level(db: f32) -> f32 {
    ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
}

/// Bar heights with fast attack and slow decay.
#[derive(Debug)]
pub struct Bars {
    levels: Vec<f32>,
    last_ms: Option<u64>,
    reduce_motion: bool,
}

impl Bars {
    pub fn new(bands: usize) -> Self {
        Self { levels: vec![0.0; bands], last_ms: None, reduce_motion: false }
    }

    pub fn set_reduce_motion(&mut self, on: bool) {
        self.reduce_motion = on;
        if on {
            self.levels.iter_mut().for_each(|l| *l = 0.0);
        }
    }

    /// True when the bars should be drawn at all.
    pub fn is_enabled(&self) -> bool {
        !self.reduce_motion
    }

    pub fn levels(&self) -> &[f32] {
        &self.levels
    }

    /// Feed magnitudes in dB. Returns true when the bars changed and a redraw is due; false when
    /// throttled (under 30 fps cap) or disabled.
    pub fn ingest(&mut self, db: &[f32], now_ms: u64) -> bool {
        if self.reduce_motion || db.is_empty() {
            return false;
        }
        if self.last_ms.map(|t| now_ms.saturating_sub(t) < MIN_FRAME_MS).unwrap_or(false) {
            return false;
        }
        self.last_ms = Some(now_ms);
        let n = self.levels.len();
        for (i, l) in self.levels.iter_mut().enumerate() {
            // Resample the source bands onto our bar count.
            let src = db[(i * db.len() / n).min(db.len() - 1)];
            *l = db_to_level(src).max(*l * 0.8);
        }
        true
    }

    pub fn clear(&mut self) {
        self.levels.iter_mut().for_each(|l| *l = 0.0);
    }
}

/// The element in the pipeline plus the latest magnitudes posted by it.
#[derive(Clone)]
pub struct SpectrumTap {
    element: gst::Element,
    latest: Arc<Mutex<Vec<f32>>>,
}

/// A `spectrum` element that stays silent until enabled; ~30 messages a second when on.
pub fn make_element() -> Option<gst::Element> {
    gst::ElementFactory::make("spectrum")
        .name("nm-spectrum")
        .property("bands", BANDS as u32)
        .property("threshold", FLOOR_DB as i32)
        .property("post-messages", false)
        .property("message-magnitude", true)
        .property("interval", (1_000_000_000 / MAX_FPS) as u64)
        .build()
        .ok()
}

/// The magnitudes (dB) in a `spectrum` element message, if it is one.
pub fn parse_message(msg: &gst::Message) -> Option<Vec<f32>> {
    let s = msg.structure()?;
    if s.name() != "spectrum" {
        return None;
    }
    let v = s.value("magnitude").ok()?;
    let out: Vec<f32> = if let Ok(l) = v.get::<gst::List>() {
        l.iter().filter_map(|x| x.get::<f32>().ok()).collect()
    } else if let Ok(a) = v.get::<gst::Array>() {
        a.iter().filter_map(|x| x.get::<f32>().ok()).collect()
    } else {
        return None;
    };
    (!out.is_empty()).then_some(out)
}

/// `nmeq ! spectrum` (whichever exist) as one bin for playbin's `audio-filter`.
pub fn build_filter(eq: Option<&gst::Element>, spectrum: Option<&gst::Element>) -> Option<gst::Element> {
    build_filter_rg(None, eq, spectrum)
}

/// The same chain with an optional ReplayGain element (`rgvolume`) in front of the EQ (W1025).
pub fn build_filter_rg(rg: Option<&gst::Element>, eq: Option<&gst::Element>, spectrum: Option<&gst::Element>) -> Option<gst::Element> {
    let parts: Vec<&gst::Element> = [rg, eq, spectrum].into_iter().flatten().collect();
    match parts.len() {
        0 => None,
        1 => Some(parts[0].clone()),
        _ => {
            let bin = gst::Bin::builder().name("nm-audio-filter").build();
            bin.add_many(parts.iter().copied()).ok()?;
            gst::Element::link_many(parts.iter().copied()).ok()?;
            let sink = gst::GhostPad::builder_with_target(&parts[0].static_pad("sink")?).ok()?.name("sink").build();
            let src = gst::GhostPad::builder_with_target(&parts[parts.len() - 1].static_pad("src")?).ok()?.name("src").build();
            bin.add_pad(&sink).ok()?;
            bin.add_pad(&src).ok()?;
            Some(bin.upcast())
        }
    }
}

impl SpectrumTap {
    /// Watch `bus` for the element's messages. A sync handler passes every message on, so the app's
    /// own bus polling is unaffected.
    pub fn attach(element: gst::Element, bus: &gst::Bus) -> Self {
        let latest: Arc<Mutex<Vec<f32>>> = Arc::default();
        let l = latest.clone();
        bus.set_sync_handler(move |_, msg| {
            if matches!(msg.view(), gst::MessageView::Element(_)) {
                if let Some(m) = parse_message(msg) {
                    *l.lock() = m;
                }
            }
            gst::BusSyncReply::Pass
        });
        Self { element, latest }
    }

    pub fn set_enabled(&self, on: bool) {
        self.element.set_property("post-messages", on);
        if !on {
            self.latest.lock().clear();
        }
    }

    pub fn latest(&self) -> Vec<f32> {
        self.latest.lock().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_map_db_to_unit_range_and_redraws_are_capped_and_a_message_flood_never_exceeds_the_cap_in_any_secon() {
        // Merged from `levels_map_db_to_unit_range_and_redraws_are_capped_at_30_fps` and `a_message_flood_never_exceeds_the_cap_in_any_second_and_reduce_motion_turns_the_bars_off`; each runs in its own closure.
        (|| {
        // Merged from `levels_map_db_to_unit_range` and `redraws_are_capped_at_30_fps`; each runs in its own closure.
        (|| {
        assert_eq!(db_to_level(-80.0), 0.0);
        assert_eq!(db_to_level(0.0), 1.0);
        assert!((db_to_level(-40.0) - 0.5).abs() < 1e-6);
        assert_eq!(db_to_level(-200.0), 0.0);
    })();
        (|| {
        let mut b = Bars::new(8);
        let db = vec![-20.0; 32];
        assert!(b.ingest(&db, 0));
        assert!(!b.ingest(&db, 20), "20 ms later is too soon");
        assert!(b.ingest(&db, MIN_FRAME_MS));
        let drawn = (0..1000u64).filter(|t| b.ingest(&db, 1000 + t)).count();
        assert!(drawn <= 31, "{drawn} frames in one second");
    })();
    })();
        (|| {
        // Merged from `a_message_flood_never_exceeds_the_cap_in_any_second` and `reduce_motion_turns_the_bars_off`; each runs in its own closure.
        (|| {
        // 1 kHz of spectrum messages for 10 s (far above the element's 30/s): every one-second
        // window must hold at most MAX_FPS redraws, and throttled messages must not touch the bars.
        let mut b = Bars::new(16);
        let loud = vec![-10.0; 64];
        let mut drawn_at = Vec::new();
        for t in 0..10_000u64 {
            if b.ingest(&loud, t) {
                drawn_at.push(t);
            }
        }
        for (i, start) in drawn_at.iter().enumerate() {
            let in_window = drawn_at[i..].iter().take_while(|t| **t < start + 1000).count() as u64;
            assert!(in_window <= MAX_FPS, "{in_window} redraws within 1 s of {start} ms");
        }
        assert!(drawn_at.len() as u64 >= 10 * MAX_FPS - 20, "still ~30 fps, not starved: {}", drawn_at.len());
        let before = b.levels().to_vec();
        assert!(!b.ingest(&[-80.0; 64], 10_000 - 1), "throttled");
        assert_eq!(b.levels(), &before[..], "a throttled message does no work");
    })();
        (|| {
        let mut b = Bars::new(8);
        b.ingest(&vec![-10.0; 8], 0);
        assert!(b.levels().iter().any(|l| *l > 0.0));
        b.set_reduce_motion(true);
        assert!(!b.is_enabled());
        assert!(b.levels().iter().all(|l| *l == 0.0));
        assert!(!b.ingest(&vec![-10.0; 8], 1000));
        b.set_reduce_motion(false);
        assert!(b.ingest(&vec![-10.0; 8], 2000));
    })();
    })();
    }

    #[test]
    fn bars_rise_fast_and_fall_slowly_and_resamples_any_band_count() {
        // Merged from `bars_rise_fast_and_fall_slowly` and `resamples_any_band_count`; each runs in its own closure.
        (|| {
        let mut b = Bars::new(1);
        b.ingest(&[0.0], 0);
        assert_eq!(b.levels()[0], 1.0);
        b.ingest(&[-80.0], 100);
        assert!((b.levels()[0] - 0.8).abs() < 1e-6);
    })();
        (|| {
        let mut b = Bars::new(4);
        assert!(b.ingest(&[-80.0, -60.0], 0));
        assert_eq!(b.levels().len(), 4);
        assert!(b.levels()[3] > b.levels()[0]);
    })();
    }

    /// Real pipeline: the filter bin passes audio and the element posts parseable messages.
    #[test]
    fn a_live_pipeline_posts_magnitudes_through_the_filter_bin() {
        gst::init().unwrap();
        let Some(spectrum) = make_element() else {
            eprintln!("no spectrum element: skipping");
            return;
        };
        let filter = build_filter(None, Some(&spectrum)).unwrap();
        // Two parts as well, to exercise the bin path.
        let ident = gst::ElementFactory::make("identity").build().unwrap();
        let spectrum2 = make_element().unwrap();
        let bin = build_filter(Some(&ident), Some(&spectrum2)).unwrap();
        for (f, el) in [(filter, spectrum), (bin, spectrum2)] {
            let pipe = gst::Pipeline::new();
            let src = gst::ElementFactory::make("audiotestsrc").property("num-buffers", 100i32).property("freq", 1000.0f64).build().unwrap();
            let conv = gst::ElementFactory::make("audioconvert").build().unwrap();
            let sink = gst::ElementFactory::make("fakesink").property("sync", false).build().unwrap();
            pipe.add_many([&src, &conv, &f, &sink]).unwrap();
            gst::Element::link_many([&src, &conv, &f, &sink]).unwrap();
            let tap = SpectrumTap::attach(el, &pipe.bus().unwrap());
            tap.set_enabled(true);
            pipe.set_state(gst::State::Playing).unwrap();
            let bus = pipe.bus().unwrap();
            let msg = bus.timed_pop_filtered(gst::ClockTime::from_seconds(10), &[gst::MessageType::Eos, gst::MessageType::Error]);
            assert!(matches!(msg.as_ref().map(|m| m.view()), Some(gst::MessageView::Eos(_))), "{msg:?}");
            pipe.set_state(gst::State::Null).unwrap();
            let m = tap.latest();
            assert_eq!(m.len(), BANDS, "bands");
            assert!(m.iter().cloned().fold(f32::MIN, f32::max) > -60.0, "a 1 kHz tone shows up: {m:?}");
        }
    }
}
