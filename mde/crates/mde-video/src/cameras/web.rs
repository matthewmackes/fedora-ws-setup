//! Verified public web cameras across Western New York (W994): cameras whose picture address was checked with a real request
//! (a current JPEG, not a web page) before being listed here (R-C1). They need no key. Each is fetched through the picture
//! fetcher, which also knows how to read WetMet's embeddable frames.

use super::model::{keep, Camera, CameraKind, Media, SourceClass};
use super::still::WETMET_FRAME;

pub struct WebCam {
    pub id: &'static str,
    pub name: &'static str,
    pub lat: f64,
    pub lon: f64,
    /// WetMet frame id (the camera WGRZ shows on its weather-camera pages).
    pub wetmet_uid: &'static str,
    pub source: &'static str,
    pub every_secs: u32,
    /// What was seen when it was verified, and when.
    pub verified: &'static str,
}

/// Every verified camera, whether or not it is inside the map's 50-mile area.
pub const VERIFIED: [WebCam; 2] = [
    WebCam { id: "wgrz-niagara", name: "Niagara River from Niagara Falls", lat: 43.0962, lon: -79.0472, wetmet_uid: "da28428f758b40ce88d1d0d2cba4914f", source: "WGRZ / WetMet", every_secs: 60, verified: "2026-11-30: a 1280x720 JPEG three minutes old, the river and Grand Island from the Seneca Niagara Casino tower" },
    WebCam { id: "wgrz-allegany", name: "I-86 at Salamanca", lat: 42.1565, lon: -78.7168, wetmet_uid: "f119458e520c05cd7a1bd4964f42c741", source: "WGRZ / WetMet", every_secs: 60, verified: "2026-11-30: a 1920x1080 JPEG three minutes old, I-86 and the hills from the Seneca Allegany Casino" },
];

fn to_camera(w: &WebCam) -> Camera {
    Camera { id: w.id.into(), name: w.name.into(), kind: CameraKind::Scenic, source: w.source.into(), class: SourceClass::Network, lat: w.lat, lon: w.lon, state: "NY".into(), county: None, media: Media::Still { url: format!("{WETMET_FRAME}{}", w.wetmet_uid), every_secs: w.every_secs } }
}

/// The verified cameras the map can show (inside the 50-mile area).
pub fn cameras() -> Vec<Camera> {
    VERIFIED.iter().map(to_camera).filter(keep).collect()
}

/// The verified cameras the map cannot show because they are beyond its 50-mile area, by name.
pub fn out_of_area() -> Vec<&'static str> {
    VERIFIED.iter().filter(|w| !keep(&to_camera(w))).map(|w| w.name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_verified_cameras_are_listed_with_a_frame_address_and_the_map_keeps_only_those_in_its_area() {
        let shown = cameras();
        assert_eq!(shown.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["wgrz-niagara"]);
        assert_eq!(out_of_area(), ["I-86 at Salamanca"], "Salamanca is about 65 miles from Buffalo");
        match &shown[0].media {
            Media::Still { url, every_secs } => assert!(url.starts_with(WETMET_FRAME) && *every_secs >= 15, "{url}"),
            m => panic!("{m:?}"),
        }
        let mut ids: Vec<_> = VERIFIED.iter().map(|w| w.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), VERIFIED.len(), "ids are unique");
        assert!(VERIFIED.iter().all(|w| w.wetmet_uid.len() == 32 && !w.verified.is_empty()));
    }
}
