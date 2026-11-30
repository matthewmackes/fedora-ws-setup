//! Home's address lookup (W997): one request to the US Census one-line geocoder (keyless), only after the user types an
//! address and presses the button. The answer is a point; nothing else is kept, and the address stays on this computer.

/// The request URL for an address (percent-encoded); `None` for an empty one.
pub fn url(address: &str) -> Option<String> {
    let a = address.trim();
    if a.is_empty() {
        return None;
    }
    let enc: String = a.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    Some(format!("https://geocoding.geo.census.gov/geocoder/locations/onelineaddress?address={enc}&benchmark=Public_AR_Current&format=json"))
}

/// The first match's (latitude, longitude) from a reply, if any.
pub fn parse(json: &str) -> Option<(f64, f64)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let c = &v["result"]["addressMatches"][0]["coordinates"];
    Some((c["y"].as_f64()?, c["x"].as_f64()?))
}

pub fn lookup(address: &str) -> Option<(f64, f64)> {
    use std::io::Read;
    let url = url(address)?;
    let mut body = String::new();
    ureq::get(&url).set("User-Agent", super::weather::USER_AGENT).timeout(std::time::Duration::from_secs(15)).call().ok()?.into_reader().take(1_000_000).read_to_string(&mut body).ok()?;
    parse(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_encoded_into_the_url_and_an_empty_one_makes_no_request() {
        assert!(url("  ").is_none());
        let u = url("1 Main St, Buffalo NY").unwrap();
        assert!(u.contains("address=1%20Main%20St%2C%20Buffalo%20NY") && u.starts_with("https://geocoding.geo.census.gov/"));
        assert!(!url("a&b=c#d").unwrap().contains("&b=c"), "no parameter injection");
    }

    #[test]
    fn the_first_match_is_latitude_then_longitude_and_no_match_is_none() {
        let hit = r#"{"result":{"addressMatches":[{"coordinates":{"x":-78.8784,"y":42.8864}},{"coordinates":{"x":0.0,"y":0.0}}]}}"#;
        assert_eq!(parse(hit), Some((42.8864, -78.8784)));
        assert_eq!(parse(r#"{"result":{"addressMatches":[]}}"#), None);
        assert_eq!(parse("not json"), None);
    }
}
