//! Which model goes with which aircraft (W1081). The set is the Flightradar24 repository's 39 glTF 1.0 models, named by type. An
//! aircraft's ICAO type designator ("A320", "B738", "E75L") maps to its own model when there is one, else to the nearest family
//! model with a note saying so (the owner's rule), else to a size-class stand-in, else to nothing.

/// The model files this reads (file stem; the repository has `.glb` for all of these). The Millennium Falcon and the An-225 are in
/// a different file layout and are not used.
pub const MODELS: [(&str, &str); 39] = [
    ("a318", "Airbus A318"), ("a319", "Airbus A319"), ("a320", "Airbus A320"), ("a321", "Airbus A321"), ("a332", "Airbus A330-200"), ("a333", "Airbus A330-300"),
    ("a343", "Airbus A340-300"), ("a346", "Airbus A340-600"), ("a359", "Airbus A350"), ("a380", "Airbus A380"), ("ask21", "ASK 21 glider"), ("atr42", "ATR 42"),
    ("b736", "Boeing 737-600"), ("b737", "Boeing 737-700"), ("b738", "Boeing 737-800"), ("b739", "Boeing 737-900"), ("b744", "Boeing 747-400"), ("b748", "Boeing 747-8"),
    ("b752", "Boeing 757-200"), ("b753", "Boeing 757-300"), ("b762", "Boeing 767-200"), ("b763", "Boeing 767-300"), ("b764", "Boeing 767-400"), ("b772", "Boeing 777-200"),
    ("b773", "Boeing 777-300"), ("b788", "Boeing 787-8"), ("b789", "Boeing 787-9"), ("bae146", "BAe 146"), ("beluga", "Airbus Beluga"), ("citation", "Cessna Citation"),
    ("crj700", "Bombardier CRJ700"), ("crj900", "Bombardier CRJ900"), ("cs100", "Bombardier CS100"), ("cs300", "Bombardier CS300"), ("e170", "Embraer E170"),
    ("e190", "Embraer E190"), ("heli", "Eurocopter EC135"), ("pa28", "Piper PA-28"), ("q400", "Bombardier Dash 8 Q400"),
];

/// A model for a type, and whether it is that very type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// A file stem from [`MODELS`].
    pub model: &'static str,
    pub exact: bool,
    /// "" when exact; otherwise what to tell the viewer, e.g. "Nearest family model: Airbus A320".
    pub note: String,
}

pub fn display_name(stem: &str) -> &'static str {
    MODELS.iter().find(|(s, _)| *s == stem).map(|(_, n)| *n).unwrap_or("")
}

fn exact(model: &'static str) -> Option<Choice> {
    Some(Choice { model, exact: true, note: String::new() })
}

fn family(model: &'static str, why: &str) -> Option<Choice> {
    Some(Choice { model, exact: false, note: format!("{why}: {}", display_name(model)) })
}

/// The model for an ICAO type designator (any case). `None` when nothing sensible exists (it is better to show no model than a
/// wrong one: an unknown type is not drawn as an airliner).
pub fn model_for(icao_type: &str) -> Option<Choice> {
    let t = icao_type.trim().to_ascii_uppercase();
    const NEAREST: &str = "Nearest family model";
    match t.as_str() {
        // Airbus narrowbodies
        "A318" => exact("a318"),
        "A319" => exact("a319"),
        "A320" => exact("a320"),
        "A321" => exact("a321"),
        "A19N" => family("a319", NEAREST),
        "A20N" => family("a320", NEAREST),
        "A21N" => family("a321", NEAREST),
        // Airbus widebodies
        "A332" => exact("a332"),
        "A333" => exact("a333"),
        "A338" => family("a332", NEAREST),
        "A339" => family("a333", NEAREST),
        "A343" | "A342" | "A341" => if t == "A343" { exact("a343") } else { family("a343", NEAREST) },
        "A345" => family("a346", NEAREST),
        "A346" => exact("a346"),
        "A359" => exact("a359"),
        "A35K" => family("a359", NEAREST),
        "A388" => exact("a380"),
        "A3ST" => exact("beluga"),
        // Boeing 737
        "B731" | "B732" | "B733" | "B734" | "B735" => family("b736", NEAREST),
        "B736" => exact("b736"),
        "B737" => exact("b737"),
        "B738" => exact("b738"),
        "B739" => exact("b739"),
        "B37M" => family("b737", NEAREST),
        "B38M" => family("b738", NEAREST),
        "B39M" | "B3XM" => family("b739", NEAREST),
        // Boeing 747, 757, 767, 777, 787
        "B744" => exact("b744"),
        "B748" => exact("b748"),
        "B741" | "B742" | "B743" | "B74S" | "B74R" => family("b744", NEAREST),
        "B752" => exact("b752"),
        "B753" => exact("b753"),
        "B762" => exact("b762"),
        "B763" => exact("b763"),
        "B764" => exact("b764"),
        "B772" => exact("b772"),
        "B773" => exact("b773"),
        "B77L" => family("b772", NEAREST),
        "B77W" => family("b773", NEAREST),
        "B788" => exact("b788"),
        "B789" => exact("b789"),
        "B78X" => family("b789", NEAREST),
        // Regional jets and turboprops
        "B461" | "B462" | "B463" => exact("bae146"),
        "CRJ7" => exact("crj700"),
        "CRJ9" | "CRJX" => if t == "CRJ9" { exact("crj900") } else { family("crj900", NEAREST) },
        "CRJ1" | "CRJ2" => family("crj700", NEAREST),
        "E170" => exact("e170"),
        "E75S" | "E75L" | "E175" => family("e170", NEAREST),
        "E190" => exact("e190"),
        "E195" | "E290" | "E295" => family("e190", NEAREST),
        "BCS1" => exact("cs100"),
        "BCS3" => exact("cs300"),
        "DH8D" => exact("q400"),
        "DH8A" | "DH8B" | "DH8C" => family("q400", NEAREST),
        "AT43" | "AT44" | "AT45" | "AT46" => exact("atr42"),
        "AT72" | "AT75" | "AT76" => family("atr42", NEAREST),
        // Business jets, light aircraft, helicopters, gliders
        "C25A" | "C25B" | "C25C" | "C500" | "C510" | "C525" | "C550" | "C560" | "C56X" | "C680" | "C700" | "C750" => if t == "C550" { exact("citation") } else { family("citation", "Nearest business-jet model") },
        "PA28" | "P28A" | "P28B" | "P28R" | "P28T" => exact("pa28"),
        "C150" | "C152" | "C172" | "C182" | "C206" | "C210" | "SR20" | "SR22" | "PA32" | "PA34" | "BE35" | "BE36" | "M20P" | "DA40" | "DA42" => family("pa28", "Nearest light-aircraft model"),
        "EC35" | "EC30" | "EC45" | "EC55" | "B06" | "B407" | "B412" | "B429" | "R22" | "R44" | "R66" | "H60" | "S76" | "S92" | "A109" | "A139" | "AS50" | "AS55" | "EC20" => family("heli", "Nearest helicopter model"),
        "GLID" | "ASK2" => family("ask21", "Nearest glider model"),
        _ => None,
    }
}

/// A stand-in for a type with no model of its own and no family: business jets (Gulfstream, Challenger, Falcon, Learjet, Hawker,
/// the light jets) draw as the Citation, said plainly in the note. Nothing else is guessed: an unknown airliner still gets no model.
/// Used by the Home card and the panel after [`model_for`] finds nothing (W1437).
pub fn stand_in_for(icao_type: &str) -> Option<Choice> {
    let t = icao_type.trim().to_ascii_uppercase();
    let jet = ["GLF", "GL5", "GL6", "GL7", "GLEX", "CL30", "CL35", "CL60", "CL64", "FA", "F900", "F2TH", "LJ", "E50P", "E55P", "H25", "HDJT", "PRM1", "SF50", "EA50", "BE40", "C25", "C68", "C75", "WW24", "ASTR", "G150", "G280"];
    if t.len() >= 3 && jet.iter().any(|p| t.starts_with(p)) {
        Some(Choice { model: "citation", exact: false, note: format!("Stand-in business-jet model, not this exact type: {}", display_name("citation")) })
    } else {
        None
    }
}

/// The model for a type, or failing that a business-jet stand-in.
pub fn model_or_stand_in(icao_type: &str) -> Option<Choice> {
    model_for(icao_type).or_else(|| stand_in_for(icao_type))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_types_get_their_own_model_and_families_get_the_nearest_with_a_label() {
        let a = model_for("a320").unwrap();
        assert_eq!((a.model, a.exact, a.note.as_str()), ("a320", true, ""));
        let neo = model_for("A20N").unwrap();
        assert_eq!((neo.model, neo.exact), ("a320", false));
        assert_eq!(neo.note, "Nearest family model: Airbus A320");
        assert_eq!(model_for("B38M").unwrap().model, "b738");
        assert_eq!(model_for("E75L").unwrap().model, "e170");
        assert_eq!(model_for("DH8C").unwrap().note, "Nearest family model: Bombardier Dash 8 Q400");
        assert_eq!(model_for("C172").unwrap().note, "Nearest light-aircraft model: Piper PA-28");
        assert_eq!(model_for("EC45").unwrap().model, "heli");
        assert!(model_for("C550").unwrap().exact && !model_for("C56X").unwrap().exact);
    }

    #[test]
    fn business_jets_without_a_model_get_the_citation_stand_in_and_say_so() {
        for t in ["GLF6", "glf4", "CL60", "F2TH", "LJ45", "E55P", "H25B"] {
            let c = model_or_stand_in(t).unwrap_or_else(|| panic!("{t}"));
            assert_eq!((c.model, c.exact), ("citation", false), "{t}");
            assert!(c.note.starts_with("Stand-in"), "{t}");
        }
        assert_eq!(model_or_stand_in("A320").unwrap().model, "a320", "a real model always wins");
        assert_eq!(model_or_stand_in("MD82"), None, "an unknown airliner is still not drawn");
        assert_eq!(model_or_stand_in(""), None);
    }

    #[test]
    fn unknown_or_empty_types_get_no_model_rather_than_a_wrong_one() {
        for t in ["", "  ", "ZZZZ", "MD82", "A306", "F35", "A225", "B52"] {
            assert_eq!(model_for(t), None, "{t:?}");
        }
        assert_eq!(model_for(" b738 ").unwrap().model, "b738", "case and spaces do not matter");
    }

    #[test]
    fn every_model_the_table_names_is_in_the_list_and_every_listed_model_is_reachable() {
        let all: Vec<&str> = MODELS.iter().map(|(s, _)| *s).collect();
        let mut reached = std::collections::HashSet::new();
        // Probe every four-letter-ish designator the table could contain.
        for t in ["A318", "A319", "A320", "A321", "A19N", "A20N", "A21N", "A332", "A333", "A338", "A339", "A343", "A342", "A345", "A346", "A359", "A35K", "A388", "A3ST", "B731", "B736", "B737", "B738", "B739", "B37M", "B38M", "B39M", "B744", "B748", "B74S", "B752", "B753", "B762", "B763", "B764", "B772", "B773", "B77L", "B77W", "B788", "B789", "B78X", "B462", "CRJ7", "CRJ9", "CRJX", "CRJ2", "E170", "E75L", "E190", "E195", "BCS1", "BCS3", "DH8D", "DH8A", "AT45", "AT72", "C550", "C56X", "PA28", "C172", "EC35", "GLID"] {
            let c = model_for(t).unwrap_or_else(|| panic!("{t}"));
            assert!(all.contains(&c.model), "{t} -> {}", c.model);
            reached.insert(c.model);
        }
        let mut missing: Vec<_> = all.iter().filter(|m| !reached.contains(**m)).collect();
        missing.sort();
        assert!(missing.is_empty(), "no type reaches: {missing:?}");
        assert_eq!(display_name("b744"), "Boeing 747-400");
        assert_eq!(display_name("nope"), "");
        let mut stems: Vec<_> = all.clone();
        stems.sort();
        stems.dedup();
        assert_eq!(stems.len(), MODELS.len(), "no duplicate model");
    }
}
