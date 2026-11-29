//! Border-crossing wait times (Q23: their own map pins). CBP publishes an RSS feed per port, per
//! crossing, updated hourly: `https://bwt.cbp.gov/api/bwtrss/rssbyportnum/HTML/ALL/<port>`.
//! Public, official, no key. These are the US-side ports only (Q5: no Canada).

use super::geo::LatLon;

pub const USER_AGENT: &str = "neighbourhood-video border wait times";

/// CBP port numbers and positions for the three Niagara-area crossings.
pub const CROSSINGS: [(&str, &str, f64, f64); 3] = [
    ("090101", "Peace Bridge", 42.9066, -78.9055),
    ("090102", "Rainbow Bridge", 43.0905, -79.0680),
    ("090103", "Whirlpool Bridge", 43.1150, -79.0700),
];

pub fn feed_url(port: &str) -> String {
    format!("https://bwt.cbp.gov/api/bwtrss/rssbyportnum/HTML/ALL/{port}")
}

#[derive(Debug, Clone, PartialEq)]
pub enum Wait {
    /// Minutes of delay and lanes open.
    Delay { minutes: u32, lanes_open: u32 },
    /// "Lanes Closed".
    Closed,
    /// "N/A" or "Update Pending": nothing to show.
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Crossing {
    pub name: String,
    pub hours: String,
    pub passenger: Wait,
    pub nexus: Wait,
    pub commercial: Wait,
    pub updated: Option<String>,
}

fn between<'a>(s: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let a = s.find(start)? + start.len();
    let b = s[a..].find(end)? + a;
    Some(&s[a..b])
}

fn parse_wait(line: &str) -> Wait {
    let l = line.trim();
    if l.contains("Lanes Closed") {
        return Wait::Closed;
    }
    // "At 10:37 pm EST 12 min delay 1 lane(s) open"
    let minutes = l.split("min delay").next().and_then(|p| p.split_whitespace().last()).and_then(|n| n.parse::<u32>().ok());
    let lanes = l.split("min delay").nth(1).and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse::<u32>().ok());
    match (minutes, lanes) {
        (Some(minutes), Some(lanes_open)) => Wait::Delay { minutes, lanes_open },
        (Some(minutes), None) => Wait::Delay { minutes, lanes_open: 0 },
        _ => Wait::Unknown,
    }
}

/// The text after `label:` up to the next `<br/>`.
fn row<'a>(section: &'a str, label: &str) -> &'a str {
    section.find(label).map(|i| &section[i + label.len()..]).and_then(|r| r.split("<br/>").next()).unwrap_or("")
}

pub fn parse(xml: &str) -> Option<Crossing> {
    let item = between(xml, "<item>", "</item>")?;
    let name = between(item, "<title>", "</title>")?.split(" - ").last()?.trim().to_string();
    let desc = between(item, "<description>", "</description>")?;
    let hours = between(desc, "Hours:", "<br/>").unwrap_or("").trim().to_string();
    let passenger_sec = desc.split("Passenger Vehicles").nth(1).unwrap_or("");
    let passenger_sec = passenger_sec.split("Pedestrian").next().unwrap_or("");
    let commercial_sec = desc.split("Commercial Vehicles").nth(1).unwrap_or("").split("Passenger Vehicles").next().unwrap_or("");
    Some(Crossing {
        name,
        hours,
        passenger: parse_wait(row(passenger_sec, "General Lanes:")),
        nexus: parse_wait(row(passenger_sec, "Nexus Lanes:")),
        commercial: parse_wait(row(commercial_sec, "General Lanes:")),
        updated: between(xml, "<pubDate>", "</pubDate>").map(|s| s.trim().to_string()),
    })
}

/// "12 min", "No delay", "Closed", or "—" for a pin label.
pub fn label(w: &Wait) -> String {
    match w {
        Wait::Delay { minutes: 0, .. } => "No delay".into(),
        Wait::Delay { minutes, .. } => format!("{minutes} min"),
        Wait::Closed => "Closed".into(),
        Wait::Unknown => "—".into(),
    }
}

pub fn position(port: &str) -> Option<LatLon> {
    CROSSINGS.iter().find(|c| c.0 == port).and_then(|c| LatLon::new(c.2, c.3))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEACE: &str = "<?xml version='1.0'?><rss><channel><pubDate>Sat, 28 Nov 2026 22:49:01 EST</pubDate><item><title>Buffalo/Niagara Falls - Peace Bridge</title><description>Hours: 24 hrs/day <br/> Date: 11/28/2026 <br/> <h4><b> Commercial Vehicles </b></h4>  Maximum Lanes: 8 <br/>General Lanes: At 10:37 pm EST 3 min delay 4 lane(s) open  <br/>Fast Lanes:  N/A  <br/> <h4><b> Passenger Vehicles </b></h4>  Maximum Lanes: 17 <br/>General Lanes: At 10:37 pm EST 12 min delay 1 lane(s) open  <br/>Nexus Lanes: At 10:37 pm EST 2 min delay 1 lane(s) open  <br/>Ready Lanes:  Lanes Closed  <br/> <h4><b> Pedestrian </b></h4>  Maximum Lanes: N/A <br/>General Lanes:  N/A  <br/>Ready Lanes:  N/A  <br/></description></item></channel></rss>";

    const WHIRLPOOL: &str = "<rss><channel><pubDate>Sat, 28 Nov 2026 22:55:52 EST</pubDate><item><title>Buffalo/Niagara Falls - Whirlpool Bridge</title><description>Hours: 7 am-11 pm <br/> Date: 11/28/2026 <br/> <h4><b> Commercial Vehicles </b></h4>  Maximum Lanes: N/A <br/>General Lanes:  Update Pending  <br/> <h4><b> Passenger Vehicles </b></h4>  Maximum Lanes: 2 <br/>General Lanes:  Update Pending  <br/>Nexus Lanes:  Update Pending  <br/> <h4><b> Pedestrian </b></h4>  Maximum Lanes: N/A <br/>General Lanes:  Update Pending  <br/></description></item></channel></rss>";

    const RAINBOW: &str = "<rss><channel><item><title>Buffalo/Niagara Falls - Rainbow Bridge</title><description>Hours: 24 hrs/day <br/> <h4><b> Commercial Vehicles </b></h4>  Maximum Lanes: N/A <br/>General Lanes:  N/A  <br/> <h4><b> Passenger Vehicles </b></h4>  Maximum Lanes: 16 <br/>General Lanes: At 10:37 pm EST 6 min delay 2 lane(s) open  <br/>Nexus Lanes:  N/A  <br/> <h4><b> Pedestrian </b></h4>  Maximum Lanes: 1 <br/>General Lanes:  Lanes Closed  <br/></description></item></channel></rss>";

    #[test]
    fn the_peace_bridge_feed_parses_and_pending_and_not_available_are_unknown_not_zero() {
        // Merged from `the_peace_bridge_feed_parses` and `pending_and_not_available_are_unknown_not_zero`; each runs in its own closure.
        (|| {
        let c = parse(PEACE).unwrap();
        assert_eq!(c.name, "Peace Bridge");
        assert_eq!(c.hours, "24 hrs/day");
        assert_eq!(c.passenger, Wait::Delay { minutes: 12, lanes_open: 1 }, "passenger car lanes, not the commercial ones");
        assert_eq!(c.nexus, Wait::Delay { minutes: 2, lanes_open: 1 });
        assert_eq!(c.commercial, Wait::Delay { minutes: 3, lanes_open: 4 });
        assert_eq!(c.updated.as_deref(), Some("Sat, 28 Nov 2026 22:49:01 EST"));
    })();
        (|| {
        let c = parse(WHIRLPOOL).unwrap();
        assert_eq!(c.hours, "7 am-11 pm");
        assert_eq!((c.passenger.clone(), c.nexus.clone(), c.commercial.clone()), (Wait::Unknown, Wait::Unknown, Wait::Unknown));
        assert_eq!(label(&c.passenger), "—", "never shows a made-up 0 minutes");
        let r = parse(RAINBOW).unwrap();
        assert_eq!(r.nexus, Wait::Unknown);
        assert_eq!(r.passenger, Wait::Delay { minutes: 6, lanes_open: 2 });
    })();
    }

    #[test]
    fn labels_and_garbage_is_none() {
        // Merged from `labels` and `garbage_is_none`; each runs in its own closure.
        (|| {
        assert_eq!(label(&Wait::Delay { minutes: 12, lanes_open: 1 }), "12 min");
        assert_eq!(label(&Wait::Delay { minutes: 0, lanes_open: 3 }), "No delay");
        assert_eq!(label(&Wait::Closed), "Closed");
    })();
        (|| {
        assert!(parse("not xml").is_none());
        assert!(parse("<rss></rss>").is_none());
    })();
    }

    #[test]
    fn the_crossings_are_inside_the_area_and_have_a_feed() {
        for (port, name, lat, lon) in CROSSINGS {
            let p = LatLon::new(lat, lon).unwrap();
            assert!(crate::cameras::geo::in_area(p), "{name}");
            assert!(feed_url(port).ends_with(port));
            assert_eq!(position(port), Some(p));
        }
    }
}
