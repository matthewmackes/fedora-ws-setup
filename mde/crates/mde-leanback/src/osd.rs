//! The on-screen display model (W865, W842): what the bottom bar, volume bar and banners show.

#[derive(Debug, Clone, PartialEq)]
pub enum OsdModel {
    /// The bottom info bar (Q20).
    Info(InfoBar),
    Volume { level: f32, muted: bool },
    /// A seek in progress: where we would land, and the step just taken.
    Seek { position_secs: i64, delta_secs: i64, duration_secs: Option<i64> },
    /// Channel number being typed, shown big on screen (W839).
    ChannelEntry(String),
    /// Brief banner after tuning (logo, number, name).
    ChannelBanner { number: Option<u32>, name: String },
    Toast(String),
    LeavePrompt,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct InfoBar {
    pub logo_url: Option<String>,
    pub number: Option<u32>,
    pub title: String,
    pub subtitle: Option<String>,
    pub now: Option<String>,
    pub next: Option<String>,
    /// 0.0–1.0 elapsed fraction of the current programme or video.
    pub progress: Option<f32>,
    /// Set when description/artwork came from the web rather than the provider (W849).
    pub enriched: bool,
}

/// The last part of an OSD's time is spent fading out.
pub const FADE_OUT_MS: u64 = 400;

/// How long each kind stays up.
pub fn ttl_ms(m: &OsdModel) -> u64 {
    match m {
        // The info bar fades after 5 s of quiet (W843, same as `idle::FADE_AFTER_MS`).
        OsdModel::Info(_) => crate::idle::FADE_AFTER_MS,
        OsdModel::Volume { .. } => 2000,
        OsdModel::Seek { .. } => 2000,
        OsdModel::ChannelEntry(_) => 1500,
        OsdModel::ChannelBanner { .. } => 3000,
        OsdModel::Toast(_) => 2500,
        OsdModel::LeavePrompt => 3000,
    }
}

/// Holds the current OSD and answers "is it visible now?". Showing a new one replaces the old, and
/// every show restarts the timer.
#[derive(Debug, Default)]
pub struct Osd {
    current: Option<(OsdModel, u64)>,
}

impl Osd {
    pub fn show(&mut self, model: OsdModel, now_ms: u64) {
        self.current = Some((model, now_ms));
    }

    pub fn hide(&mut self) {
        self.current = None;
    }

    /// How opaque to draw the OSD at `now_ms`: fully for most of its time, then a linear fade over the last
    /// [`FADE_OUT_MS`] (a hard cut looks like a glitch on a TV). 0.0 when nothing is showing.
    pub fn opacity(&self, now_ms: u64) -> f32 {
        match &self.current {
            Some((m, t)) => {
                let age = now_ms.saturating_sub(*t);
                let ttl = ttl_ms(m);
                if age >= ttl {
                    0.0
                } else {
                    let left = ttl - age;
                    if left >= FADE_OUT_MS { 1.0 } else { left as f32 / FADE_OUT_MS as f32 }
                }
            }
            None => 0.0,
        }
    }

    pub fn visible(&self, now_ms: u64) -> Option<&OsdModel> {
        match &self.current {
            Some((m, t)) if now_ms.saturating_sub(*t) < ttl_ms(m) => Some(m),
            _ => None,
        }
    }
}

/// Volume as a percentage for display, clamped.
pub fn percent(level: f32) -> u32 {
    (level.clamp(0.0, 1.5) * 100.0).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_osd_fades_out_over_its_last_400_ms_and_is_invisible_when_expired_or_hidden() {
        let mut o = Osd::default();
        assert_eq!(o.opacity(0), 0.0, "nothing showing");
        o.show(OsdModel::Volume { level: 0.5, muted: false }, 1000); // 2 s
        assert_eq!(o.opacity(1000), 1.0);
        assert_eq!(o.opacity(2599), 1.0, "full until the last 400 ms");
        let mid = o.opacity(2800);
        assert!((mid - 0.5).abs() < 0.01, "halfway through the fade: {mid}");
        assert!(o.opacity(2999) < 0.01);
        assert_eq!(o.opacity(3000), 0.0, "expired");
        o.show(OsdModel::Toast("x".into()), 5000);
        assert_eq!(o.opacity(5100), 1.0, "a new OSD restarts at full opacity");
        o.hide();
        assert_eq!(o.opacity(5100), 0.0);
        // Every kind is longer than the fade, so none is born already fading.
        for m in [OsdModel::Info(Default::default()), OsdModel::Volume { level: 0.0, muted: false }, OsdModel::ChannelEntry(String::new()), OsdModel::LeavePrompt] {
            assert!(ttl_ms(&m) > FADE_OUT_MS * 2, "{m:?}");
        }
    }

    #[test]
    fn info_bar_lasts_five_seconds_and_a_new_osd_replaces_and_restarts_the_timer_and_percent_is_clamped() {
        // Merged from `info_bar_lasts_four_seconds_and_a_new_osd_replaces_and_restarts_the_timer` and `percent_is_clamped`; each runs in its own closure.
        (|| {
        // Merged from `info_bar_lasts_four_seconds` and `a_new_osd_replaces_and_restarts_the_timer`; each runs in its own closure.
        (|| {
        let mut o = Osd::default();
        o.show(OsdModel::Info(InfoBar { title: "News".into(), ..Default::default() }), 1000);
        assert!(o.visible(5999).is_some());
        assert!(o.visible(6000).is_none(), "5 s after it was shown");
    })();
        (|| {
        let mut o = Osd::default();
        o.show(OsdModel::Volume { level: 0.5, muted: false }, 0);
        o.show(OsdModel::Volume { level: 0.55, muted: false }, 1500);
        assert_eq!(o.visible(3000), Some(&OsdModel::Volume { level: 0.55, muted: false }));
        assert!(o.visible(3600).is_none());
    })();
    })();
        (|| {
        assert_eq!(percent(0.55), 55);
        assert_eq!(percent(-1.0), 0);
        assert_eq!(percent(9.0), 150);
    })();
    }
}
