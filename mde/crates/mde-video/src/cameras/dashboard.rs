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

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(id: &str, sev: Severity) -> Alert {
        Alert { id: id.into(), event: "Lake Effect Snow Warning".into(), severity: sev, headline: String::new(), area: "Erie".into(), ends: None, zones: vec![] }
    }

    #[test]
    fn cameras_rotate_and_wrap() {
        let mut d = Dashboard::new(3, 0.0);
        assert!(d.tick(19.0, &[]).is_empty());
        assert_eq!(d.tick(20.0, &[]), vec![DashEvent::Show(1)]);
        assert_eq!(d.tick(40.0, &[]), vec![DashEvent::Show(2)]);
        assert_eq!(d.tick(60.0, &[]), vec![DashEvent::Show(0)], "wraps");
    }

    #[test]
    fn a_new_serious_alert_raises_one_banner() {
        let mut d = Dashboard::new(2, 0.0);
        let a = [alert("a1", Severity::Severe)];
        assert_eq!(d.tick(1.0, &a), vec![DashEvent::Banner("Lake Effect Snow Warning".into())]);
        assert!(d.banner(2.0).unwrap().contains("Erie"));
        assert!(d.tick(2.0, &a).is_empty(), "the same alert never banners twice");
        assert!(d.banner(32.0).is_none(), "the banner goes quiet after 30 s");
    }

    #[test]
    fn minor_alerts_do_not_interrupt() {
        let mut d = Dashboard::new(2, 0.0);
        assert!(d.tick(1.0, &[alert("w", Severity::Minor)]).is_empty());
    }

    #[test]
    fn any_key_leaves_and_is_consumed_once() {
        let mut d = Dashboard::new(2, 0.0);
        assert!(d.key(), "the first key only leaves the dashboard");
        assert!(!d.is_active());
        assert!(!d.key(), "the next key is a normal key");
        assert!(d.tick(100.0, &[]).is_empty(), "an inactive dashboard does nothing");
    }

    #[test]
    fn an_empty_rotation_is_harmless() {
        let mut d = Dashboard::new(0, 0.0);
        assert!(d.tick(500.0, &[]).is_empty());
    }
}
