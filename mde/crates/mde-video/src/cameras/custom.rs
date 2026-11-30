//! The user's own cameras (W994): a list in `cameras.json` of picture addresses the user knows are public. Each becomes a
//! camera pin like any other. Nothing is checked on the network here; a picture that never loads shows "No picture"
//! in the camera view. Entries that cannot be shown (a missing name, an address that is not http or https, a position
//! outside the 50-mile area or in Canada) are dropped and listed so the Settings tab can say why.

use super::config::CustomCamera;
use super::model::{Camera, CameraKind, Media, SourceClass};

pub const DEFAULT_EVERY_SECS: u32 = 15;
pub const MIN_EVERY_SECS: u32 = 5;

/// A camera from one entry, or the reason it was dropped.
pub fn to_camera(i: usize, c: &CustomCamera) -> Result<Camera, String> {
    let name = c.name.trim();
    if name.is_empty() {
        return Err(format!("camera #{} has no name", i + 1));
    }
    let url = c.url.trim();
    if !super::still::url_ok(url) {
        return Err(format!("{name}: the address must start with http:// or https:// and have no spaces"));
    }
    let every = c.every_secs.unwrap_or(DEFAULT_EVERY_SECS).max(MIN_EVERY_SECS);
    let cam = Camera { id: format!("custom-{}", i + 1), name: name.to_string(), kind: CameraKind::Scenic, source: "Added by you".into(), class: SourceClass::Network, lat: c.lat, lon: c.lon, state: "NY".into(), county: None, media: Media::Still { url: url.to_string(), every_secs: every } };
    if cam.band().is_none() {
        return Err(format!("{name}: it is outside the 50-mile area"));
    }
    Ok(cam)
}

/// All usable cameras, and a plain sentence for each entry that was dropped.
pub fn load(list: &[CustomCamera]) -> (Vec<Camera>, Vec<String>) {
    let (mut ok, mut why) = (vec![], vec![]);
    for (i, c) in list.iter().enumerate() {
        match to_camera(i, c) {
            Ok(cam) => ok.push(cam),
            Err(e) => why.push(e),
        }
    }
    (ok, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, url: &str, lat: f64, lon: f64, every: Option<u32>) -> CustomCamera {
        CustomCamera { name: name.into(), url: url.into(), lat, lon, every_secs: every }
    }

    #[test]
    fn a_good_entry_becomes_a_camera_with_a_sane_refresh_and_bad_entries_say_why() {
        let (cams, why) = load(&[
            c("Canalside", "https://example.org/cam.jpg", 42.878, -78.876, Some(30)),
            c("Fast", "http://example.org/f.jpg", 42.9, -78.8, Some(1)),
            c("Default", "https://example.org/d.jpg", 42.9, -78.8, None),
            c("  ", "https://example.org/x.jpg", 42.9, -78.8, None),
            c("Bad address", "file:///etc/passwd", 42.9, -78.8, None),
            c("Far", "https://example.org/far.jpg", 43.16, -77.61, None),
        ]);
        assert_eq!(cams.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Canalside", "Fast", "Default"]);
        let every = |i: usize| match &cams[i].media {
            Media::Still { every_secs, .. } => *every_secs,
            _ => 0,
        };
        assert_eq!((every(0), every(1), every(2)), (30, MIN_EVERY_SECS, DEFAULT_EVERY_SECS), "never faster than every 5 s");
        assert_eq!((cams[0].id.as_str(), cams[0].source.as_str(), cams[0].state.as_str()), ("custom-1", "Added by you", "NY"));
        assert_eq!(why.len(), 3);
        assert!(why[0].contains("no name") && why[1].contains("http") && why[2].contains("50-mile"), "{why:?}");
        assert!(cams.iter().all(super::super::model::keep), "every kept camera is shown by the map");
    }

    #[test]
    fn the_config_reads_the_list_and_an_old_config_without_it_still_loads() {
        let with: super::super::config::CameraConfig = serde_json::from_str(r#"{"custom_cameras":[{"name":"A","url":"https://x/a.jpg","lat":42.9,"lon":-78.8}]}"#).unwrap();
        assert_eq!(with.custom_cameras.len(), 1);
        assert_eq!(with.custom_cameras[0].every_secs, None);
        let old: super::super::config::CameraConfig = serde_json::from_str(r#"{"ny511_key":null}"#).unwrap();
        assert!(old.custom_cameras.is_empty());
    }
}
