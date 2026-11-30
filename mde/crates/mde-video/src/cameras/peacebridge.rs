//! The Peace Bridge Authority's public traffic cameras (W994, the owner's request to add bridge and border cameras). The
//! Authority publishes them as live YouTube streams on its own channel and lists them on its Traffic Cameras page; the stream
//! ids rotate, so the page is read each time. Each stream's live thumbnail (YouTube's `maxresdefault_live.jpg`, a current
//! frame with the camera's own date and time burned in, kept for about five minutes) is the picture the camera system shows.
//! Verified 2026-11-30: all six streams live, thumbnails current. Needs no key.

use super::model::{Camera, CameraKind, Media, SourceClass};

pub const PAGE: &str = "https://www.peacebridge.com/media-room/traffic-cameras/";
/// The Peace Bridge crossing (the same point the border pins use). The cameras are placed here, spread a little so the pins do
/// not sit on top of each other: their exact positions are not published, so these are NOT surveyed positions.
const CROSSING: (f64, f64) = (42.9066, -78.9055);
/// A frame older than this is the thumbnail's own cache; refreshing faster gains nothing.
pub const EVERY_SECS: u32 = 60;

/// A heading's text without any markup inside it ("I-190 To U.S. Duty Free<br>" gives "I-190 To U.S. Duty Free").
fn clean_name(raw: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unescape(html: &str) -> String {
    html.replace("&quot;", "\"").replace("\\/", "/").replace("&amp;", "&")
}

/// (camera name, YouTube video id) pairs, in page order: each `<h2>` heading names the stream that follows it.
pub fn parse_page(html: &str) -> Vec<(String, String)> {
    let t = unescape(html);
    let mut out = Vec::new();
    let mut name: Option<String> = None;
    let mut i = 0;
    while i < t.len() {
        let h = t[i..].find("<h2 class=\"elementor-heading-title").map(|p| p + i);
        let v = t[i..].find("youtube_url\":\"https://www.youtube.com/watch?v=").map(|p| p + i);
        match (h, v) {
            (Some(h), v) if v.is_none_or(|v| h < v) => {
                let after = &t[h..];
                if let (Some(gt), Some(end)) = (after.find('>'), after.find("</h2>")) {
                    if gt < end {
                        name = Some(clean_name(&after[gt + 1..end])).filter(|n| !n.is_empty());
                    }
                }
                i = h + 10;
            }
            (_, Some(v)) => {
                let start = v + "youtube_url\":\"https://www.youtube.com/watch?v=".len();
                let id: String = t[start..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
                if id.len() == 11 {
                    if let Some(n) = &name {
                        out.push((n.clone(), id));
                    }
                }
                i = start;
            }
            _ => break,
        }
    }
    out
}

/// A camera for each (name, id); a repeated name gets a number so every pin is distinguishable.
pub fn to_cameras(pairs: &[(String, String)]) -> Vec<Camera> {
    let mut seen: std::collections::HashMap<&str, usize> = Default::default();
    pairs
        .iter()
        .enumerate()
        .map(|(k, (name, id))| {
            let n = seen.entry(name.as_str()).or_insert(0);
            *n += 1;
            let shown = if *n > 1 { format!("{name} ({n})") } else { name.clone() };
            // A small ring around the crossing (about 100-150 m), one slot per camera.
            let a = k as f64 * std::f64::consts::TAU / pairs.len().max(1) as f64;
            let (lat, lon) = (CROSSING.0 + 0.0012 * a.sin(), CROSSING.1 + 0.0016 * a.cos());
            Camera {
                id: format!("pb-{id}"),
                name: format!("Peace Bridge \u{2013} {shown}"),
                kind: CameraKind::Traffic,
                source: "Peace Bridge Authority".into(),
                class: SourceClass::Official,
                lat,
                lon,
                state: "NY".into(),
                county: None,
                media: Media::Still { url: format!("https://i.ytimg.com/vi/{id}/maxresdefault_live.jpg"), every_secs: EVERY_SECS },
            }
        })
        .collect()
}

/// Read the Authority's page and make the cameras; `None` when it cannot be reached or lists none.
pub fn fetch() -> Option<Vec<Camera>> {
    use std::io::Read;
    let mut body = String::new();
    ureq::get(PAGE).set("User-Agent", "Mozilla/5.0 neighbourhood-video").timeout(std::time::Duration::from_secs(20)).call().ok()?.into_reader().take(2_000_000).read_to_string(&mut body).ok()?;
    let cams = to_cameras(&parse_page(&body));
    (!cams.is_empty()).then_some(cams)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real page's structure (Elementor): a heading, then a video widget whose settings hold the YouTube address.
    const PAGE_HTML: &str = r#"<h1 class="elementor-heading-title elementor-size-default">Traffic Cameras</h1>
<h2 class="elementor-heading-title elementor-size-default">U.S. Inspection Plaza</h2><div data-settings="{&quot;youtube_url&quot;:&quot;https:\/\/www.youtube.com\/watch?v=9En2186vo5g&amp;ab_channel=PeaceBridgeAuthority&quot;,&quot;autoplay&quot;:&quot;yes&quot;}"></div>
<h2 class="elementor-heading-title elementor-size-default">Canadian Inspection Lanes</h2><div data-settings="{&quot;youtube_url&quot;:&quot;https:\/\/www.youtube.com\/watch?v=WPMgP2C3_co&amp;ab_channel=PeaceBridgeAuthority&quot;}"></div>
<h2 class="elementor-heading-title elementor-size-default">Canadian Inspection Lanes</h2><div data-settings="{&quot;youtube_url&quot;:&quot;https:\/\/www.youtube.com\/watch?v=yygTuX5JaKg&amp;ab_channel=PeaceBridgeAuthority&quot;}"></div>
<h2 class="elementor-heading-title elementor-size-default">Duty <b>Free</b><br> Lanes<br></h2><div data-settings="{&quot;youtube_url&quot;:&quot;https:\/\/www.youtube.com\/watch?v=abcdefghijk&amp;x=1&quot;}"></div>
<h2 class="elementor-heading-title elementor-size-default">Not a camera</h2><p>no video follows</p>"#;

    #[test]
    fn the_page_gives_each_cameras_name_and_current_stream_id_in_order() {
        let p = parse_page(PAGE_HTML);
        assert_eq!(p, vec![("U.S. Inspection Plaza".to_string(), "9En2186vo5g".to_string()), ("Canadian Inspection Lanes".into(), "WPMgP2C3_co".into()), ("Canadian Inspection Lanes".into(), "yygTuX5JaKg".into()), ("Duty Free Lanes".into(), "abcdefghijk".into())]);
        assert!(parse_page("<html>nothing</html>").is_empty() && parse_page("").is_empty());
    }

    #[test]
    fn the_cameras_are_pictures_at_the_crossing_with_unique_names_and_ids_and_all_kept_by_the_map() {
        let cams = to_cameras(&parse_page(PAGE_HTML));
        assert_eq!(cams.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Peace Bridge \u{2013} U.S. Inspection Plaza", "Peace Bridge \u{2013} Canadian Inspection Lanes", "Peace Bridge \u{2013} Canadian Inspection Lanes (2)", "Peace Bridge \u{2013} Duty Free Lanes"]);
        let mut ids: Vec<_> = cams.iter().map(|c| c.id.clone()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 4);
        match &cams[0].media {
            Media::Still { url, every_secs } => assert_eq!((url.as_str(), *every_secs), ("https://i.ytimg.com/vi/9En2186vo5g/maxresdefault_live.jpg", EVERY_SECS)),
            m => panic!("{m:?}"),
        }
        assert!(cams.iter().all(|c| (c.lat - CROSSING.0).abs() < 0.002 && (c.lon - CROSSING.1).abs() < 0.002), "all within about 200 m of the crossing");
        assert!(cams.iter().all(super::super::model::keep), "the map shows every one");
        assert!(cams.iter().all(|c| c.source == "Peace Bridge Authority"));
    }

    /// Network check (run with `--ignored`): the Authority's page lists cameras and each one's live thumbnail is a current picture.
    #[test]
    #[ignore]
    fn live_peace_bridge_cameras_give_pictures() {
        let cams = fetch().expect("the Peace Bridge page lists cameras");
        assert!(cams.len() >= 4, "{} cameras", cams.len());
        for c in &cams {
            let Media::Still { url, .. } = &c.media else { panic!("{c:?}") };
            match super::super::still::fetch(url, None) {
                Ok(super::super::still::Fetched::Image { bytes, .. }) => {
                    assert!(super::super::still::looks_like_image(&bytes) && bytes.len() > 5_000, "{}: {} bytes", c.name, bytes.len());
                    eprintln!("{}: {} bytes", c.name, bytes.len());
                }
                other => panic!("{}: {other:?}", c.name),
            }
        }
    }
}
