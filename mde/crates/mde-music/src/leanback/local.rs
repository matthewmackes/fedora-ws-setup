//! Local items for Happening Now (W1060): earthquakes within 500 km of Buffalo from the USGS, and the border waits at the four
//! Buffalo-Niagara crossings from US Customs and Border Protection (both keyless), as news items. Flights are not here yet.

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

const CBP_URL: &str = "https://bwt.cbp.gov/xml/bwt.xml";
const CROSSINGS: [&str; 4] = ["Peace Bridge", "Rainbow Bridge", "Lewiston Bridge", "Whirlpool Bridge"];

/// The waits at the Buffalo-Niagara crossings from CBP's XML, one item each. The figures are for cars entering the United States
/// (what CBP measures); a closed crossing says so, and a crossing with no figure says it has none rather than guessing.
pub fn parse_border(xml: &str, now: i64) -> Vec<Item> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return vec![] };
    let text = |n: roxmltree::Node, tag: &str| n.children().find(|c| c.has_tag_name(tag)).and_then(|c| c.text()).map(|t| t.trim().to_string()).unwrap_or_default();
    let mut items = vec![];
    for port in doc.descendants().filter(|n| n.has_tag_name("port")) {
        if text(port, "port_name") != "Buffalo/Niagara Falls" {
            continue;
        }
        let name = text(port, "crossing_name");
        if !CROSSINGS.contains(&name.as_str()) {
            continue;
        }
        let lanes = port.children().find(|c| c.has_tag_name("passenger_vehicle_lanes")).and_then(|l| l.children().find(|c| c.has_tag_name("standard_lanes")));
        let (status, delay, open, updated) = lanes.map(|l| (text(l, "operational_status"), text(l, "delay_minutes"), text(l, "lanes_open"), text(l, "update_time"))).unwrap_or_default();
        let closed = text(port, "port_status").to_lowercase().contains("closed");
        let line = if closed {
            "closed".to_string()
        } else {
            match delay.parse::<u32>() {
                Ok(0) => format!("no wait{}", lanes_note(&open)),
                Ok(m) => format!("{m} min wait{}", lanes_note(&open)),
                Err(_) => if status.is_empty() || status == "N/A" { "no wait time reported".to_string() } else { status.clone() },
            }
        };
        items.push(Item {
            kind: Kind::News,
            source: "CBP".into(),
            text: format!("{name}: {line} (cars entering the US)"),
            published: Some(now),
            expires: None,
            url: Some("https://bwt.cbp.gov/".into()),
            note: None,
            summary: Some(format!("{name}, passenger vehicles, standard lanes. {line}. {}From US Customs and Border Protection; this is the wait to enter the United States, not Canada.", if updated.is_empty() { String::new() } else { format!("Updated {updated}. ") })),
        });
    }
    items
}

fn lanes_note(open: &str) -> String {
    match open.parse::<u32>() { Ok(n) if n > 0 => format!(", {n} lane{} open", if n == 1 { "" } else { "s" }), _ => String::new() }
}

pub fn fetch() -> Vec<Item> {
    use std::io::Read;
    let mut body = String::new();
    let ok = ureq::get(URL).set("User-Agent", "neighbourhood-music happening now").timeout(std::time::Duration::from_secs(20)).call().ok().and_then(|r| r.into_reader().take(400_000).read_to_string(&mut body).ok());
    let mut items = if ok.is_some() { parse(&body) } else { vec![] };
    let mut xml = String::new();
    let ok = ureq::get(CBP_URL).set("User-Agent", "neighbourhood-music happening now").timeout(std::time::Duration::from_secs(20)).call().ok().and_then(|r| r.into_reader().take(2_000_000).read_to_string(&mut xml).ok());
    if ok.is_some() {
        items.extend(parse_border(&xml, chrono::Utc::now().timestamp()));
    }
    items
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

    const CBP: &str = r#"<border_wait_time><port><port_name>Buffalo/Niagara Falls</port_name><crossing_name>Peace Bridge</crossing_name><port_status>Open</port_status><passenger_vehicle_lanes><standard_lanes><operational_status>delay</operational_status><update_time>At 1:07 pm EST</update_time><delay_minutes>12</delay_minutes><lanes_open>3</lanes_open></standard_lanes></passenger_vehicle_lanes></port><port><port_name>Buffalo/Niagara Falls</port_name><crossing_name>Rainbow Bridge</crossing_name><port_status>Open</port_status><passenger_vehicle_lanes><standard_lanes><operational_status>no delay</operational_status><delay_minutes>0</delay_minutes><lanes_open>1</lanes_open></standard_lanes></passenger_vehicle_lanes></port><port><port_name>Buffalo/Niagara Falls</port_name><crossing_name>Whirlpool Bridge</crossing_name><port_status>Closed</port_status></port><port><port_name>Buffalo/Niagara Falls</port_name><crossing_name>Lewiston Bridge</crossing_name><port_status>Open</port_status><passenger_vehicle_lanes><standard_lanes><operational_status>N/A</operational_status><delay_minutes /></standard_lanes></passenger_vehicle_lanes></port><port><port_name>Detroit</port_name><crossing_name>Ambassador Bridge</crossing_name><port_status>Open</port_status></port></border_wait_time>"#;

    #[test]
    fn border_waits_are_read_for_the_four_local_crossings_only_and_say_what_they_do_not_know() {
        let items = parse_border(CBP, 100);
        let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(texts, [
            "Peace Bridge: 12 min wait, 3 lanes open (cars entering the US)",
            "Rainbow Bridge: no wait, 1 lane open (cars entering the US)",
            "Whirlpool Bridge: closed (cars entering the US)",
            "Lewiston Bridge: no wait time reported (cars entering the US)",
        ]);
        assert!(items[0].summary.as_deref().unwrap().contains("Updated At 1:07 pm EST."));
        assert!(items[0].summary.as_deref().unwrap().contains("not Canada"));
        assert!(items.iter().all(|i| i.source == "CBP" && i.published == Some(100)));
        assert!(parse_border("nonsense", 0).is_empty() && parse_border("<a/>", 0).is_empty());
    }

    /// The real feed, saved when this was written: the four crossings are found and every line is sane.
    #[test]
    fn the_real_cbp_reply_gives_four_crossings() {
        let Ok(xml) = std::fs::read_to_string(std::env::var("NV_CBP_XML").unwrap_or_default()) else { return };
        let items = parse_border(&xml, 0);
        assert_eq!(items.len(), 4, "{:?}", items.iter().map(|i| &i.text).collect::<Vec<_>>());
        assert!(items.iter().all(|i| i.text.contains("(cars entering the US)")));
    }
}
