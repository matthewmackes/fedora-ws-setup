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

/// How long each kind stays up.
pub fn ttl_ms(m: &OsdModel) -> u64 {
    match m {
        OsdModel::Info(_) => 4000,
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
    fn info_bar_lasts_four_seconds_and_a_new_osd_replaces_and_restarts_the_timer_and_percent_is_clamped() {
        // Merged from `info_bar_lasts_four_seconds_and_a_new_osd_replaces_and_restarts_the_timer` and `percent_is_clamped`; each runs in its own closure.
        (|| {
        // Merged from `info_bar_lasts_four_seconds` and `a_new_osd_replaces_and_restarts_the_timer`; each runs in its own closure.
        (|| {
        let mut o = Osd::default();
        o.show(OsdModel::Info(InfoBar { title: "News".into(), ..Default::default() }), 1000);
        assert!(o.visible(4999).is_some());
        assert!(o.visible(5000).is_none());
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
