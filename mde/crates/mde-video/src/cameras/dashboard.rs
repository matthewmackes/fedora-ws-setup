//! Dashboard mode (W917, Q22): the map full-screen and hands-off. Cameras rotate on a timer,
//! alerts show as banners, scanner audio keeps playing, and any key returns to normal browsing.
//! Pure model with the clock passed in.

use super::weather::{Alert, Severity};

/// Seconds each camera is shown before the next one.
pub const ROTATE_SECS: f64 = 20.0;
/// How long a new alert banner stays up before it quietens to a thin strip.
pub const BANNER_SECS: f64 = 30.0;

#[derive(Debug, Clone, PartialEq)]
pub enum DashEvent {
    /// Show this camera (index into the rotation list).
    Show(usize),
    /// A new alert arrived: raise a banner.
    Banner(String),
}

#[derive(Debug)]
pub struct Dashboard {
    count: usize,
    index: usize,
    last_rotate: f64,
    seen_alerts: Vec<String>,
    banner_until: f64,
    banner: Option<String>,
    active: bool,
}

impl Dashboard {
    /// `count` cameras in the rotation.
    pub fn new(count: usize, now: f64) -> Self {
        Self { count, index: 0, last_rotate: now, seen_alerts: vec![], banner_until: 0.0, banner: None, active: true }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn index(&self) -> usize {
        self.index
    }

    /// Any key leaves Dashboard mode and is NOT also acted on (like waking the screensaver).
    /// Returns true when the key was consumed by leaving.
    pub fn key(&mut self) -> bool {
        std::mem::replace(&mut self.active, false)
    }

    pub fn banner(&self, now: f64) -> Option<&str> {
        self.banner.as_deref().filter(|_| now < self.banner_until)
    }

    /// Drive the dashboard: rotate cameras and raise banners for alerts not seen before. Only
    /// moderate-and-above alerts raise a banner (a wind advisory should not interrupt).
    pub fn tick(&mut self, now: f64, alerts: &[Alert]) -> Vec<DashEvent> {
        let mut out = Vec::new();
        if !self.active {
            return out;
        }
        for a in alerts {
            if a.severity >= Severity::Moderate && !self.seen_alerts.contains(&a.id) {
                self.seen_alerts.push(a.id.clone());
                self.banner = Some(format!("{}: {}", a.event, a.area));
                self.banner_until = now + BANNER_SECS;
                out.push(DashEvent::Banner(a.event.clone()));
            }
        }
        if self.count > 0 && now - self.last_rotate >= ROTATE_SECS {
            self.last_rotate = now;
            self.index = (self.index + 1) % self.count;
            out.push(DashEvent::Show(self.index));
        }
        out
    }
}

/// The map's alert banner (Q6): a red banner for each NEW alert at or above `min` severity, shown for
/// [`BANNER_SECS`] and then left to the chyron's tag. Works on any alert source (the chyron's NWS, marine
/// and IPAWS items), identified by their text, so one alert never banners twice.
#[derive(Debug)]
pub struct BannerWatch {
    min: Severity,
    seen: std::collections::HashSet<String>,
    text: Option<String>,
    until: f64,
}

impl BannerWatch {
    pub fn new(min: Severity) -> Self {
        Self { min, seen: Default::default(), text: None, until: 0.0 }
    }

    /// `alerts` are (severity, banner text). Returns the banner to show now, if any.
    pub fn tick(&mut self, now: f64, alerts: &[(Severity, String)]) -> Option<&str> {
        // The worst new alert wins when several arrive together.
        let mut fresh: Vec<&(Severity, String)> = alerts.iter().filter(|(sev, t)| *sev >= self.min && !self.seen.contains(t)).collect();
        fresh.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some((_, t)) = fresh.first() {
            self.text = Some(t.clone());
            self.until = now + BANNER_SECS;
        }
        for (sev, t) in alerts {
            if *sev >= self.min {
                self.seen.insert(t.clone());
            }
        }
        if now >= self.until {
            self.text = None;
        }
        self.text.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(id: &str, sev: Severity) -> Alert {
        Alert { id: id.into(), event: "Lake Effect Snow Warning".into(), severity: sev, headline: String::new(), area: "Erie".into(), ends: None, zones: vec![], polygon: vec![] }
    }

    #[test]
    fn the_map_banner_shows_a_new_severe_alert_for_thirty_and_an_amber_alert_always_banners_and_the_worst_new_al() {
        // Merged from `the_map_banner_shows_a_new_severe_alert_for_thirty_seconds_then_leaves_it_to_the_chyron` and `an_amber_alert_always_banners_and_the_worst_new_alert_wins`; each runs in its own closure.
        (|| {
        let mut w = BannerWatch::new(Severity::Severe);
        let alerts = vec![(Severity::Severe, "LAKE EFFECT SNOW WARNING: Erie".to_string()), (Severity::Minor, "WIND ADVISORY: Erie".to_string())];
        assert_eq!(w.tick(1.0, &alerts), Some("LAKE EFFECT SNOW WARNING: Erie"), "the minor alert never banners");
        assert_eq!(w.tick(20.0, &alerts), Some("LAKE EFFECT SNOW WARNING: Erie"), "still up");
        assert_eq!(w.tick(32.0, &alerts), None, "gone after 30 s; the same alert does not come back");
        assert_eq!(w.tick(500.0, &alerts), None);
    })();
        (|| {
        let mut w = BannerWatch::new(Severity::Severe);
        let both = vec![(Severity::Severe, "GALE WARNING: Lake Erie".to_string()), (Severity::Extreme, "CHILD ABDUCTION EMERGENCY: Erie, NY".to_string())];
        assert_eq!(w.tick(0.0, &both), Some("CHILD ABDUCTION EMERGENCY: Erie, NY"));
        // A later, different alert replaces it.
        let mut more = both.clone();
        more.push((Severity::Extreme, "TORNADO WARNING: Niagara".to_string()));
        assert_eq!(w.tick(5.0, &more), Some("TORNADO WARNING: Niagara"));
    })();
    }

    #[test]
    fn nothing_to_show_means_no_banner_and_cameras_rotate_and_wrap() {
        // Merged from `nothing_to_show_means_no_banner` and `cameras_rotate_and_wrap`; each runs in its own closure.
        (|| {
        let mut w = BannerWatch::new(Severity::Severe);
        assert_eq!(w.tick(0.0, &[]), None);
        assert_eq!(w.tick(1.0, &[(Severity::Moderate, "WINTER STORM WATCH".into())]), None, "below the threshold");
    })();
        (|| {
        let mut d = Dashboard::new(3, 0.0);
        assert!(d.tick(19.0, &[]).is_empty());
        assert_eq!(d.tick(20.0, &[]), vec![DashEvent::Show(1)]);
        assert_eq!(d.tick(40.0, &[]), vec![DashEvent::Show(2)]);
        assert_eq!(d.tick(60.0, &[]), vec![DashEvent::Show(0)], "wraps");
    })();
    }

    #[test]
    fn a_new_serious_alert_raises_one_banner_and_minor_alerts_do_not_interrupt() {
        // Merged from `a_new_serious_alert_raises_one_banner` and `minor_alerts_do_not_interrupt`; each runs in its own closure.
        (|| {
        let mut d = Dashboard::new(2, 0.0);
        let a = [alert("a1", Severity::Severe)];
        assert_eq!(d.tick(1.0, &a), vec![DashEvent::Banner("Lake Effect Snow Warning".into())]);
        assert!(d.banner(2.0).unwrap().contains("Erie"));
        assert!(d.tick(2.0, &a).is_empty(), "the same alert never banners twice");
        assert!(d.banner(32.0).is_none(), "the banner goes quiet after 30 s");
    })();
        (|| {
        let mut d = Dashboard::new(2, 0.0);
        assert!(d.tick(1.0, &[alert("w", Severity::Minor)]).is_empty());
    })();
    }

    #[test]
    fn any_key_leaves_and_is_consumed_once_and_an_empty_rotation_is_harmless() {
        // Merged from `any_key_leaves_and_is_consumed_once` and `an_empty_rotation_is_harmless`; each runs in its own closure.
        (|| {
        let mut d = Dashboard::new(2, 0.0);
        assert!(d.key(), "the first key only leaves the dashboard");
        assert!(!d.is_active());
        assert!(!d.key(), "the next key is a normal key");
        assert!(d.tick(100.0, &[]).is_empty(), "an inactive dashboard does nothing");
    })();
        (|| {
        let mut d = Dashboard::new(0, 0.0);
        assert!(d.tick(500.0, &[]).is_empty());
    })();
    }
}
