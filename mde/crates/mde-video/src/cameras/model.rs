//! The data the Cameras tab shows: cameras, their kind and source, and the scanner feeds.

use super::geo::{miles_from_buffalo, Band, LatLon};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CameraKind {
    Traffic,
    Weather,
    Scenic,
    Harbour,
    City,
}

impl CameraKind {
    pub fn label(self) -> &'static str {
        match self {
            CameraKind::Traffic => "Traffic",
            CameraKind::Weather => "Weather",
            CameraKind::Scenic => "Scenic",
            CameraKind::Harbour => "Harbour",
            CameraKind::City => "City",
        }
    }
}

/// Who publishes it (Q3: official, webcam networks and local commercial webcams are all allowed,
/// but only feeds their owner publishes for public viewing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SourceClass {
    Official,
    Network,
    Commercial,
}

/// How the picture is delivered (Q6: live video where a stream exists, otherwise a refreshing still).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Media {
    /// HLS/RTSP/MJPEG stream URL.
    Stream(String),
    /// A JPEG that refreshes every `every_secs`.
    Still { url: String, every_secs: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub id: String,
    pub name: String,
    pub kind: CameraKind,
    pub source: String,
    pub class: SourceClass,
    pub lat: f64,
    pub lon: f64,
    /// Two-letter US state. Q5: US side only, so this must be "NY" or another US state; anything
    /// else (e.g. "ON") is dropped by [`Camera::is_us`]. Coordinates alone cannot decide this.
    pub state: String,
    pub county: Option<String>,
    pub media: Media,
}

impl Camera {
    pub fn pos(&self) -> Option<LatLon> {
        LatLon::new(self.lat, self.lon)
    }

    pub fn is_us(&self) -> bool {
        const US: [&str; 51] = ["AL", "AK", "AZ", "AR", "CA", "CO", "CT", "DE", "DC", "FL", "GA", "HI", "ID", "IL", "IN", "IA", "KS", "KY", "LA", "ME", "MD", "MA", "MI", "MN", "MS", "MO", "MT", "NE", "NV", "NH", "NJ", "NM", "NY", "NC", "ND", "OH", "OK", "OR", "PA", "RI", "SC", "SD", "TN", "TX", "UT", "VT", "VA", "WA", "WV", "WI", "WY"];
        US.contains(&self.state.to_uppercase().as_str())
    }

    pub fn miles(&self) -> Option<f64> {
        self.pos().map(miles_from_buffalo)
    }

    pub fn band(&self) -> Option<Band> {
        self.miles().and_then(Band::of)
    }

    /// Only an http(s) or rtsp URL is ever opened; anything else is rejected at load time.
    pub fn media_url_ok(&self) -> bool {
        let u = match &self.media {
            Media::Stream(u) => u,
            Media::Still { url, .. } => url,
        };
        u.starts_with("https://") || u.starts_with("http://") || u.starts_with("rtsp://")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Service {
    Police,
    Fire,
    /// One feed that carries both (e.g. a combined dispatch): it covers police and fire.
    Combined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FeedSource {
    Broadcastify,
    OpenMhz,
    Direct,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioFeed {
    pub id: String,
    pub name: String,
    pub service: Service,
    pub source: FeedSource,
    pub lat: f64,
    pub lon: f64,
    /// The area this feed covers, as a radius around its position in miles.
    pub coverage_miles: f64,
    pub stream_url: Option<String>,
}

impl AudioFeed {
    pub fn pos(&self) -> Option<LatLon> {
        LatLon::new(self.lat, self.lon)
    }
}

/// A camera is kept when it is in the US, inside the 50-mile area, and has a usable URL.
pub fn keep(c: &Camera) -> bool {
    c.is_us() && c.band().is_some() && c.media_url_ok()
}

/// Group the kept cameras by distance band, each band nearest first.
pub fn by_band(cams: &[Camera]) -> Vec<(Band, Vec<&Camera>)> {
    Band::ALL
        .iter()
        .map(|b| {
            let mut v: Vec<&Camera> = cams.iter().filter(|c| keep(c) && c.band() == Some(*b)).collect();
            v.sort_by(|a, b| a.miles().partial_cmp(&b.miles()).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.name.cmp(&b.name)));
            (*b, v)
        })
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam(id: &str, lat: f64, lon: f64, state: &str, url: &str) -> Camera {
        Camera { id: id.into(), name: id.into(), kind: CameraKind::Traffic, source: "511NY".into(), class: SourceClass::Official, lat, lon, state: state.into(), county: None, media: Media::Still { url: url.into(), every_secs: 10 } }
    }

    #[test]
    fn us_only_is_decided_by_state_not_coordinates_and_out_of_area_and_unusable_urls_are_dropped() {
        // Merged from `us_only_is_decided_by_state_not_coordinates` and `out_of_area_and_unusable_urls_are_dropped`; each runs in its own closure.
        (|| {
        // Fort Erie, Ontario is ~ 8 miles from Buffalo, inside the circle, but Canadian.
        let fort_erie = cam("fe", 42.9, -78.93, "ON", "https://x/a.jpg");
        assert!(fort_erie.band().is_some(), "inside the 50-mile circle");
        assert!(!fort_erie.is_us());
        assert!(!keep(&fort_erie), "Q5: no Canada");
        assert!(keep(&cam("b", 42.89, -78.88, "NY", "https://x/b.jpg")));
        assert!(cam("b", 42.89, -78.88, "ny", "https://x/b.jpg").is_us(), "case-insensitive");
    })();
        (|| {
        assert!(!keep(&cam("roc", 43.1566, -77.6088, "NY", "https://x/r.jpg")), "Rochester is beyond 50 miles");
        assert!(!keep(&cam("bad", 42.89, -78.88, "NY", "file:///etc/passwd")), "only http(s)/rtsp");
        assert!(!keep(&cam("bad2", 42.89, -78.88, "NY", "javascript:alert(1)")));
        assert!(keep(&cam("ok", 42.89, -78.88, "NY", "rtsp://x/stream")));
    })();
    }

    #[test]
    fn grouped_by_band_nearest_first_and_empty_bands_are_omitted() {
        // Merged from `grouped_by_band_nearest_first` and `empty_bands_are_omitted`; each runs in its own closure.
        (|| {
        let cams = vec![
            cam("far", 42.4895, -79.3349, "NY", "https://x/1.jpg"),  // Dunkirk ~ 35 mi
            cam("near2", 42.95, -78.85, "NY", "https://x/2.jpg"),
            cam("near1", 42.89, -78.88, "NY", "https://x/3.jpg"),
            cam("mid", 43.0962, -79.0377, "NY", "https://x/4.jpg"), // Niagara Falls ~ 17 mi
            cam("canada", 42.9, -78.93, "ON", "https://x/5.jpg"),
        ];
        let g = by_band(&cams);
        let names: Vec<(Band, Vec<&str>)> = g.iter().map(|(b, v)| (*b, v.iter().map(|c| c.id.as_str()).collect())).collect();
        assert_eq!(names, vec![(Band::Near, vec!["near1", "near2"]), (Band::Mid, vec!["mid"]), (Band::Far, vec!["far"])]);
    })();
        (|| {
        let cams = [cam("n", 42.89, -78.88, "NY", "https://x/1.jpg")];
        let g = by_band(&cams);
        assert_eq!(g.len(), 1);
    })();
    }

    #[test]
    fn cameras_round_trip_through_json() {
        let c = cam("x", 42.89, -78.88, "NY", "https://x/1.jpg");
        let back: Camera = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}
