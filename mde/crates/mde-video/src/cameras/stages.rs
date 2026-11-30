//! Flood stages for the two river gauges the Conditions tab reads (W993). The values are the NWS's own, from the National
//! Water Prediction Service (`api.water.noaa.gov/nwps/v1/gauges/<id>`, fetched 2026-11-29): they are published numbers,
//! not estimates. A gauge shows as a pin on the map only when its stage reaches the action stage.

use super::geo::LatLon;
use super::layers::Gauge;

pub struct Station {
    /// The USGS site number the readings come from (`layers::RIVER_SITES`).
    pub site: &'static str,
    /// The NWS gauge id.
    pub lid: &'static str,
    pub name: &'static str,
    pub pos: LatLon,
    /// Stage thresholds in feet: action, minor, moderate, major.
    pub stages: [f64; 4],
}

pub const STATIONS: [Station; 2] = [
    Station { site: "04214500", lid: "GDVN6", name: "Buffalo Creek at Gardenville", pos: LatLon { lat: 42.854722, lon: -78.755278 }, stages: [6.0, 7.0, 8.0, 9.0] },
    Station { site: "04215000", lid: "EBZN6", name: "Cazenovia Creek at Ebenezer", pos: LatLon { lat: 42.829722, lon: -78.775278 }, stages: [8.0, 10.0, 12.0, 14.0] },
];

const NAMES: [&str; 4] = ["action", "minor", "moderate", "major"];

pub fn station(site: &str) -> Option<&'static Station> {
    STATIONS.iter().find(|s| s.site == site)
}

/// The highest threshold the stage has reached: "action", "minor", "moderate" or "major"; `None` below the action stage.
pub fn level(site: &str, height_ft: f64) -> Option<&'static str> {
    let st = station(site)?;
    st.stages.iter().rposition(|t| height_ft >= *t).map(|i| NAMES[i])
}

/// The gauges that are at or above action stage, as (station, stage name, height).
pub fn notable(gauges: &[Gauge]) -> Vec<(&'static Station, &'static str, f64)> {
    gauges.iter().filter_map(|g| Some((station(&g.site)?, level(&g.site, g.height_ft?)?, g.height_ft?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gauge_is_notable_only_from_its_action_stage_and_names_the_highest_stage_reached() {
        assert_eq!(level("04214500", 5.9), None);
        assert_eq!(level("04214500", 6.0), Some("action"));
        assert_eq!(level("04214500", 7.5), Some("minor"));
        assert_eq!(level("04214500", 9.0), Some("major"));
        assert_eq!(level("04215000", 9.9), Some("action"), "Cazenovia's action stage is 8 ft, minor 10 ft");
        assert_eq!(level("04215000", 12.0), Some("moderate"));
        assert_eq!(level("99999999", 50.0), None, "an unknown site is never flagged");
        let g = |site: &str, h: Option<f64>| Gauge { site: site.into(), discharge_cfs: None, height_ft: h };
        let n = notable(&[g("04214500", Some(7.2)), g("04215000", Some(3.0)), g("04215000", None), g("0000", Some(99.0))]);
        assert_eq!(n.len(), 1);
        assert_eq!((n[0].0.lid, n[0].1), ("GDVN6", "minor"));
    }

    #[test]
    fn both_stations_are_in_the_rivers_the_conditions_tab_reads_and_thresholds_rise() {
        for s in &STATIONS {
            assert!(super::super::layers::RIVER_SITES.contains(&s.site));
            assert!(s.stages.windows(2).all(|w| w[0] < w[1]), "{}", s.lid);
        }
    }
}
