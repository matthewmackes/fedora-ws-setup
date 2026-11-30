//! Local items for Happening Now (W1060): earthquakes within 500 km of Buffalo from the USGS (keyless), as news items. Border
//! waits and flights are not here yet (no verified keyless source was checked).

use nv::cameras::chyron::{Item, Kind};

const URL: &str = "https://earthquake.usgs.gov/fdsnws/event/1/query?format=geojson&latitude=42.89&longitude=-78.88&maxradiuskm=500&minmagnitude=2&limit=10&orderby=time";

/// Earthquakes from a USGS GeoJSON reply, newest first, as ticker items.
pub fn parse(json: &str) -> Vec<Item> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    let Some(features) = v["features"].as_array() else { return vec![] };
    features
        .iter()
        .filter_map(|f| {
            let p = &f["properties"];
            let (mag, place) = (p["mag"].as_f64()?, p["place"].as_str()?);
            let published = p["time"].as_i64().map(|ms| ms / 1000);
            let felt = p["felt"].as_u64().filter(|n| *n > 0).map(|n| format!(" Felt by {n} {}.", if n == 1 { "person" } else { "people" })).unwrap_or_default();
            Some(Item {
                kind: Kind::News,
                source: "USGS".into(),
                text: format!("M{mag:.1} earthquake: {place}"),
                published,
                expires: None,
                url: p["url"].as_str().map(String::from),
                note: None,
                summary: Some(format!("Magnitude {mag:.1}, {place}.{felt} From the USGS earthquake catalogue.")),
            })
        })
        .collect()
}

pub fn fetch() -> Vec<Item> {
    use std::io::Read;
    let mut body = String::new();
    let ok = ureq::get(URL).set("User-Agent", "neighbourhood-music happening now").timeout(std::time::Duration::from_secs(20)).call().ok().and_then(|r| r.into_reader().take(400_000).read_to_string(&mut body).ok());
    if ok.is_some() { parse(&body) } else { vec![] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quakes_become_news_items_with_a_summary_and_bad_replies_give_nothing() {
        let j = r#"{"features":[{"properties":{"mag":2.34,"place":"4 km SSE of La Conception, Canada","time":1794275788360,"felt":2,"url":"https://earthquake.usgs.gov/earthquakes/eventpage/us7000tx8e"}},{"properties":{"mag":null,"place":"x"}},{"properties":{"mag":3.0,"place":"Lake Ontario","time":1000,"felt":1}}]}"#;
        let items = parse(j);
        assert_eq!(items.len(), 2, "the entry without a magnitude is skipped");
        assert_eq!(items[0].text, "M2.3 earthquake: 4 km SSE of La Conception, Canada");
        assert_eq!(items[0].published, Some(1794275788));
        assert_eq!(items[0].source, "USGS");
        assert!(items[0].summary.as_deref().unwrap().contains("Felt by 2 people."));
        assert!(items[1].summary.as_deref().unwrap().contains("Felt by 1 person."));
        assert!(parse("nonsense").is_empty() && parse("{}").is_empty());
    }
}
