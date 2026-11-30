//! The weather for the Visual Stage (W1046): the latest observation from the NWS station at Buffalo (KBUF), keyless, the same
//! source the WNY Now console uses. Refreshed every ten minutes on its own thread. This small fetch is to move into
//! `mde-stage` when the shared weather code is moved there (W1047).

use stage::Sky;

const URL: &str = "https://api.weather.gov/stations/KBUF/observations/latest";

/// The sky and the temperature (°F) from an NWS observation, or `None` when the reply has no description.
pub fn parse(json: &str) -> Option<(Sky, Option<f64>)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let p = &v["properties"];
    let text = p["textDescription"].as_str()?;
    let temp_f = p["temperature"]["value"].as_f64().map(|c| c * 9.0 / 5.0 + 32.0);
    Some((Sky::from_summary(text), temp_f))
}

pub fn fetch() -> Option<(Sky, Option<f64>)> {
    use std::io::Read;
    let mut body = String::new();
    ureq::get(URL).set("User-Agent", "neighbourhood-music visual stage").timeout(std::time::Duration::from_secs(20)).call().ok()?.into_reader().take(200_000).read_to_string(&mut body).ok()?;
    parse(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_observation_becomes_a_sky_and_a_fahrenheit_temperature() {
        let j = r#"{"properties":{"textDescription":"Light Rain","temperature":{"value":10.0}}}"#;
        let (sky, t) = parse(j).unwrap();
        assert_eq!(sky, Sky::Rain);
        assert!((t.unwrap() - 50.0).abs() < 1e-9);
        let no_temp = r#"{"properties":{"textDescription":"Mostly Clear","temperature":{"value":null}}}"#;
        assert_eq!(parse(no_temp), Some((Sky::Clear, None)));
        assert!(parse(r#"{"properties":{}}"#).is_none() && parse("nonsense").is_none());
    }
}
