//! Size facts for each model (wingspan, length, typical seats), shown beside the hologram. They describe the MODEL shown, a
//! typical example of the type, so when a nearest-family model stands in for the real aircraft the facts are labelled as the
//! model's. Round published figures; seats are a typical two-class layout (0 where it does not apply).

/// (file stem, wingspan or rotor diameter in metres, length in metres, typical seats)
pub const SPECS: [(&str, f32, f32, u32); 39] = [
    ("a318", 34.1, 31.4, 107), ("a319", 34.1, 33.8, 124), ("a320", 35.8, 37.6, 150), ("a321", 35.8, 44.5, 185), ("a332", 60.3, 58.8, 250), ("a333", 60.3, 63.7, 277),
    ("a343", 60.3, 63.7, 277), ("a346", 63.5, 75.4, 380), ("a359", 64.8, 66.8, 325), ("a380", 79.8, 72.7, 525), ("ask21", 17.0, 8.3, 2), ("atr42", 24.6, 22.7, 48),
    ("b736", 34.3, 31.2, 110), ("b737", 35.8, 33.6, 126), ("b738", 35.8, 39.5, 162), ("b739", 35.8, 42.1, 180), ("b744", 64.4, 70.7, 416), ("b748", 68.4, 76.3, 467),
    ("b752", 38.0, 47.3, 200), ("b753", 38.0, 54.4, 243), ("b762", 47.6, 48.5, 181), ("b763", 47.6, 54.9, 218), ("b764", 51.9, 61.4, 245), ("b772", 60.9, 63.7, 305),
    ("b773", 60.9, 73.9, 368), ("b788", 60.1, 56.7, 242), ("b789", 60.1, 62.8, 290), ("bae146", 26.3, 26.2, 82), ("beluga", 44.8, 56.2, 0), ("citation", 15.9, 14.4, 8),
    ("crj700", 23.2, 32.3, 70), ("crj900", 24.9, 36.4, 76), ("cs100", 35.1, 35.0, 108), ("cs300", 35.1, 38.7, 130), ("e170", 26.0, 29.9, 72),
    ("e190", 28.7, 36.2, 100), ("heli", 10.2, 12.2, 7), ("pa28", 10.7, 7.2, 4), ("q400", 28.4, 32.8, 78),
];

pub fn spec_for(stem: &str) -> Option<(f32, f32, u32)> {
    SPECS.iter().find(|(s, ..)| *s == stem).map(|(_, w, l, n)| (*w, *l, *n))
}

/// "Wingspan 35.8 m · length 39.5 m · about 162 seats (Boeing 737-800, typical)", or `None` for an unknown model. A glider,
/// helicopter or freighter has no seat count and says so by leaving it out.
pub fn describe(stem: &str) -> Option<String> {
    let (span, len, seats) = spec_for(stem)?;
    let name = crate::catalog::display_name(stem);
    let span_word = if stem == "heli" { "Rotor" } else { "Wingspan" };
    let seats_part = if seats > 0 { format!(" \u{b7} about {seats} seats") } else { String::new() };
    Some(format!("{span_word} {span:.1} m \u{b7} length {len:.1} m{seats_part} ({name}, typical)"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::MODELS;

    #[test]
    fn every_model_has_sane_size_facts_and_the_description_names_the_model_shown() {
        for (stem, _) in MODELS.iter() {
            let (w, l, n) = spec_for(stem).unwrap_or_else(|| panic!("no specs for {stem}"));
            assert!((8.0..90.0).contains(&w) && (7.0..80.0).contains(&l) && n < 600, "{stem}: {w} {l} {n}");
        }
        assert_eq!(SPECS.len(), MODELS.len());
        assert_eq!(describe("b738").unwrap(), "Wingspan 35.8 m \u{b7} length 39.5 m \u{b7} about 162 seats (Boeing 737-800, typical)");
        assert!(!describe("beluga").unwrap().contains("seats"), "a freighter has no seat count");
        assert!(describe("heli").unwrap().starts_with("Rotor 10.2 m"));
        assert!(describe("nope").is_none());
    }
}
