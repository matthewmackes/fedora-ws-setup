//! The alert chime (W987): a 1.4 s two-note Vorbis clip bundled in the binary, played through GStreamer on its own
//! small pipeline. It is a short sound effect, not a media player, so it does not touch the one-thing-plays rule
//! (R-C5) for the TV and radio feeds. Silent where there is no audio output; never panics.

use gstreamer as gst;
use gstreamer::prelude::*;
use std::cell::RefCell;

const CHIME: &[u8] = include_bytes!("../../../data/sounds/alert-chime.ogg");

thread_local! {
    static PLAYING: RefCell<Option<gst::Element>> = const { RefCell::new(None) };
}

/// Where the clip is written so GStreamer can read it (once per login session).
fn path() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let p = dir.join("neighbourhood-video-alert-chime.ogg");
    if std::fs::metadata(&p).map(|m| m.len() as usize).ok() != Some(CHIME.len()) {
        std::fs::write(&p, CHIME).ok()?;
    }
    Some(p)
}

/// Play the chime once. Does nothing (and says nothing) when it cannot.
pub fn play() {
    if gst::init().is_err() {
        return;
    }
    let Some(p) = path() else { return };
    let Some(uri) = p.to_str().map(|s| format!("file://{s}")) else { return };
    let Ok(el) = gst::ElementFactory::make("playbin").property("uri", uri).build() else { return };
    // A fake video sink: playbin would otherwise try to open a window for a clip with no picture.
    if let Ok(fake) = gst::ElementFactory::make("fakesink").build() {
        el.set_property("video-sink", &fake);
    }
    if el.set_state(gst::State::Playing).is_err() {
        let _ = el.set_state(gst::State::Null);
        return;
    }
    PLAYING.with(|c| {
        if let Some(old) = c.borrow_mut().replace(el) {
            let _ = old.set_state(gst::State::Null);
        }
    });
    // Release it once the clip is over.
    gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(2_500), || {
        PLAYING.with(|c| {
            if let Some(el) = c.borrow_mut().take() {
                let _ = el.set_state(gst::State::Null);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_bundled_clip_is_a_short_ogg() {
        assert!(super::CHIME.starts_with(b"OggS"), "an Ogg container");
        assert!(super::CHIME.len() > 1_000 && super::CHIME.len() < 60_000, "{} bytes", super::CHIME.len());
    }
}
