//! The 511NY camera connector (W995). `GET https://511ny.org/api/getcameras?key=<key>&format=json` returns every camera;
//! the key comes from the user's saved config and is sent only to 511ny.org. The response shape is the one the 511 platform
//! documents for its cameras endpoint (Id, Source, SourceId, Roadway, Direction, Latitude, Longitude, Location, Name,
//! Views[{Id, Url, Status, Description}]); it has been checked against that documentation and against recorded samples
//! in the tests, NOT yet against a live 511NY response (no key was available to test with). The parser is therefore strict:
//! a camera missing a position, a name or an enabled view address is dropped, never filled in (R-C1, R-C3).

use super::model::{Camera, CameraKind, Media, SourceClass};
use serde_json::Value;

pub const USER_AGENT: &str = "neighbourhood-video 511NY traffic cameras";
/// Seconds between picture refreshes for a 511NY view.
pub const EVERY_SECS: u32 = 15;

/// The request URL. The key is percent-encoded; an empty key makes no request.
pub fn url(key: &str) -> Option<String> {
    let k = key.trim();
    if k.is_empty() {
        return None;
    }
    let enc: String = k.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    Some(format!("https://511ny.org/api/getcameras?key={enc}&format=json"))
}

/// A short display name: the camera's own name, else its location text.
fn name_of(c: &Value) -> Option<String> {
    ["Name", "Location"].iter().find_map(|k| c[*k].as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The first view that is enabled and has an http(s) address (a camera may have several views).
fn view_url(c: &Value) -> Option<String> {
    c["Views"].as_array()?.iter().find_map(|v| {
        let enabled = v["Status"].as_str().map(|s| s.eq_ignore_ascii_case("enabled")).unwrap_or(true);
        let url = v["Url"].as_str()?.trim();
        (enabled && (url.starts_with("https://") || url.starts_with("http://"))).then(|| url.to_string())
    })
}

/// The cameras in a reply that are usable, in the app's own model. Everything is `Traffic` and `Official`.
pub fn parse(json: &str) -> Vec<Camera> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    let Some(list) = v.as_array() else { return vec![] };
    list.iter()
        .filter_map(|c| {
            let (lat, lon) = (c["Latitude"].as_f64()?, c["Longitude"].as_f64()?);
            let id = c["Id"].as_i64().map(|i| i.to_string()).or_else(|| c["Id"].as_str().map(String::from))?;
            let mut name = name_of(c)?;
            if let Some(road) = c["Roadway"].as_str().map(str::trim).filter(|r| !r.is_empty()) {
                if !name.to_ascii_lowercase().contains(&road.to_ascii_lowercase()) {
                    name = format!("{road}: {name}");
                }
            }
            let url = view_url(c)?;
            Some(Camera { id: format!("ny511-{id}"), name, kind: CameraKind::Traffic, source: "511NY".into(), class: SourceClass::Official, lat, lon, state: "NY".into(), county: None, media: Media::Still { url, every_secs: EVERY_SECS } })
        })
        .collect()
}

/// The cameras worth showing: US, inside the 50-mile area, a usable address (`model::keep`).
pub fn parse_near(json: &str) -> Vec<Camera> {
    parse(json).into_iter().filter(super::model::keep).collect()
}

/// Fetch and parse (off the UI thread). `None` when the request failed or the key is missing; a reply that parsed to
/// no cameras is `Some(vec![])` only when the service answered with an empty list.
pub fn fetch(key: &str) -> Option<Vec<Camera>> {
    use std::io::Read;
    let url = url(key)?;
    let mut body = String::new();
    ureq::get(&url).set("User-Agent", USER_AGENT).timeout(std::time::Duration::from_secs(40)).call().ok()?.into_reader().take(40_000_000).read_to_string(&mut body).ok()?;
    let v: Value = serde_json::from_str(&body).ok()?;
    v.is_array().then(|| parse_near(&body))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[
      {"Id":186,"Source":"NYSDOT","SourceId":"591","Roadway":"I-190","Direction":"Southbound","Latitude":42.8864,"Longitude":-78.8784,"Location":"I-190 SB at Church St","SortOrder":0,"Views":[{"Id":186,"Url":"https://511ny.org/map/Cctv/186","Status":"Enabled","Description":"I-190 SB at Church St","SortId":0}],"Name":"BUF-0186"},
      {"Id":187,"Source":"NYSDOT","Roadway":"I-90","Latitude":43.1566,"Longitude":-77.6088,"Location":"I-90 at Rochester","Views":[{"Id":187,"Url":"https://511ny.org/map/Cctv/187","Status":"Enabled"}],"Name":"ROC-0187"},
      {"Id":188,"Roadway":"NY 33","Latitude":42.93,"Longitude":-78.80,"Location":"NY 33 at Bailey","Views":[{"Id":188,"Url":"https://511ny.org/map/Cctv/188","Status":"Disabled"},{"Id":189,"Url":"https://511ny.org/map/Cctv/189","Status":"Enabled"}],"Name":"BUF-0188"},
      {"Id":190,"Latitude":42.90,"Longitude":-78.85,"Location":"No views here","Views":[],"Name":"BUF-0190"},
      {"Id":191,"Latitude":42.90,"Location":"No longitude","Views":[{"Url":"https://x/y"}],"Name":"BUF-0191"},
      {"Id":192,"Latitude":42.95,"Longitude":-78.9,"Views":[{"Url":"javascript:alert(1)","Status":"Enabled"}],"Name":"BUF-0192"},
      {"Latitude":42.9,"Longitude":-78.9,"Views":[{"Url":"https://x/y","Status":"Enabled"}],"Name":"No id"}
    ]"#;

    #[test]
    fn the_request_encodes_the_key_and_an_empty_key_makes_no_request() {
        assert_eq!(url("  "), None);
        assert_eq!(url("abc123").as_deref(), Some("https://511ny.org/api/getcameras?key=abc123&format=json"));
        assert!(!url("a&format=xml").unwrap().contains("&format=xml"), "no parameter injection");
    }

    #[test]
    fn only_cameras_with_a_position_a_name_an_id_and_an_enabled_http_view_are_kept() {
        let all = parse(SAMPLE);
        let ids: Vec<&str> = all.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["ny511-186", "ny511-187", "ny511-188"], "no views, no longitude, an unsafe address and no id are all dropped: {ids:?}");
        let c = &all[0];
        assert_eq!((c.name.as_str(), c.source.as_str(), c.state.as_str(), c.kind), ("I-190: BUF-0186", "511NY", "NY", CameraKind::Traffic));
        assert_eq!(c.media, Media::Still { url: "https://511ny.org/map/Cctv/186".into(), every_secs: EVERY_SECS });
        // A disabled view is skipped for the enabled one after it.
        assert_eq!(all[2].media, Media::Still { url: "https://511ny.org/map/Cctv/189".into(), every_secs: EVERY_SECS });
    }

    #[test]
    fn only_the_cameras_inside_the_fifty_mile_area_are_shown_and_garbage_replies_give_none() {
        let near = parse_near(SAMPLE);
        assert_eq!(near.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ny511-186", "ny511-188"], "Rochester is beyond 50 miles");
        assert!(parse("not json").is_empty());
        assert!(parse(r#"{"error":"bad key"}"#).is_empty());
        assert!(parse("[]").is_empty());
    }
}
