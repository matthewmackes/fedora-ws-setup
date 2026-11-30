//! Carrier colours for the hologram (the owner's choice: tint the hologram by carrier). A small table keyed by the callsign's
//! three-letter ICAO airline prefix, for the operators seen around Buffalo; anything else keeps the default cyan. These are
//! plain colours, not logos (the owner holds no logo licence).

pub const DEFAULT_RGB: [f32; 3] = [0.20, 0.85, 0.95];
/// The hologram when the aircraft is squawking an emergency.
pub const EMERGENCY_RGB: [f32; 3] = [1.0, 0.25, 0.25];

/// (ICAO prefix, airline name, colour).
const CARRIERS: [(&str, &str, [f32; 3]); 18] = [
    ("AAL", "American Airlines", [0.45, 0.75, 1.00]),
    ("DAL", "Delta Air Lines", [0.95, 0.35, 0.40]),
    ("UAL", "United Airlines", [0.35, 0.60, 1.00]),
    ("SWA", "Southwest Airlines", [1.00, 0.80, 0.20]),
    ("JBU", "JetBlue", [0.30, 0.55, 0.95]),
    ("ASA", "Alaska Airlines", [0.20, 0.85, 0.75]),
    ("NKS", "Spirit Airlines", [1.00, 0.90, 0.15]),
    ("FFT", "Frontier Airlines", [0.35, 0.85, 0.45]),
    ("ACA", "Air Canada", [1.00, 0.40, 0.40]),
    ("WJA", "WestJet", [0.30, 0.80, 0.85]),
    ("FDX", "FedEx", [0.70, 0.45, 0.95]),
    ("UPS", "UPS", [0.85, 0.65, 0.30]),
    ("RPA", "Republic Airways", [0.55, 0.70, 0.95]),
    ("ENY", "Envoy", [0.55, 0.75, 1.00]),
    ("SKW", "SkyWest", [0.60, 0.75, 0.90]),
    ("EDV", "Endeavor Air", [0.95, 0.45, 0.50]),
    ("PDT", "Piedmont", [0.55, 0.75, 1.00]),
    ("JIA", "PSA Airlines", [0.55, 0.75, 1.00]),
];

/// The colour for an aircraft: red for an emergency, else the carrier's, else the default.
pub fn rgb_for(callsign: &str, emergency: bool) -> [f32; 3] {
    if emergency {
        return EMERGENCY_RGB;
    }
    carrier(callsign).map(|(_, c)| c).unwrap_or(DEFAULT_RGB)
}

/// The airline a callsign belongs to, from its three-letter prefix followed by a flight number ("DAL1234"): (name, colour).
pub fn carrier(callsign: &str) -> Option<(&'static str, [f32; 3])> {
    let cs = callsign.trim().to_ascii_uppercase();
    let (prefix, rest) = (cs.get(..3)?, cs.get(3..)?);
    // A real airline callsign is the prefix and then a number ("DAL1234"); "N123AB" style registrations are not.
    if !rest.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    CARRIERS.iter().find(|(p, _, _)| *p == prefix).map(|(_, n, c)| (*n, *c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_carriers_callsign_gives_its_name_and_colour_and_anything_else_the_default() {
        assert_eq!(carrier("DAL1234").unwrap().0, "Delta Air Lines");
        assert_eq!(carrier(" acx12 "), None, "an unknown prefix");
        assert_eq!(carrier("ACA880").unwrap().0, "Air Canada");
        assert_eq!(carrier("N123AB"), None, "a registration is not a callsign");
        assert_eq!(carrier("DALX1"), None, "a prefix must be followed by a number");
        assert_eq!(carrier(""), None);
        assert_eq!(rgb_for("UNKNOWN", false), DEFAULT_RGB);
        assert_ne!(rgb_for("SWA12", false), DEFAULT_RGB);
    }

    #[test]
    fn an_emergency_is_red_whatever_the_carrier() {
        assert_eq!(rgb_for("DAL1234", true), EMERGENCY_RGB);
        assert_eq!(rgb_for("", true), EMERGENCY_RGB);
        let mut seen = std::collections::HashSet::new();
        assert!(CARRIERS.iter().all(|(p, _, c)| seen.insert(*p) && c.iter().all(|v| (0.0..=1.0).contains(v))), "unique prefixes and valid colours");
    }
}
