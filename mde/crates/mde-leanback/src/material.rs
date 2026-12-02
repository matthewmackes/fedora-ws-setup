//! The Android platform icon set (Material Symbols, Apache-2.0) for the HF-Player-style look (W1086/W1087). The SVGs are bundled
//! (assets/material, with the licence); this only picks one by name and fills it with a colour. The pure part is tested; drawing is in `view.rs`.

pub const AMBER: &str = "#ff9a1f";

const ICONS: &[(&str, &str)] = &[
    ("play", include_str!("../assets/material/play_arrow.svg")),
    ("pause", include_str!("../assets/material/pause.svg")),
    ("next", include_str!("../assets/material/skip_next.svg")),
    ("previous", include_str!("../assets/material/skip_previous.svg")),
    ("shuffle", include_str!("../assets/material/shuffle.svg")),
    ("repeat", include_str!("../assets/material/repeat.svg")),
    ("heart", include_str!("../assets/material/favorite.svg")),
    ("queue", include_str!("../assets/material/queue_music.svg")),
    ("eq", include_str!("../assets/material/equalizer.svg")),
    // Original glyphs (assets/glyphs) for the empty / offline / error states.
    ("add", include_str!("../assets/glyphs/add.svg")),
    ("search", include_str!("../assets/glyphs/search.svg")),
    ("wifi_off", include_str!("../assets/glyphs/wifi_off.svg")),
    ("error", include_str!("../assets/glyphs/error.svg")),
    ("folder_open", include_str!("../assets/glyphs/folder_open.svg")),
    ("lock", include_str!("../assets/glyphs/lock.svg")),
];

pub fn names() -> Vec<&'static str> {
    ICONS.iter().map(|(n, _)| *n).collect()
}

/// The SVG for `name` filled with `colour` (e.g. "#ff9a1f"), or `None` for an unknown name.
pub fn svg(name: &str, colour: &str) -> Option<String> {
    let raw = ICONS.iter().find(|(n, _)| *n == name)?.1;
    Some(raw.replacen("<path", &format!("<path fill=\"{colour}\""), 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_a_real_svg_that_takes_the_colour_and_unknown_names_are_none() {
        for n in names() {
            let s = svg(n, AMBER).unwrap();
            assert!(s.starts_with("<svg") && s.contains(&format!("fill=\"{AMBER}\"")) && s.contains("<path"), "{n}");
        }
        assert_eq!(names().len(), 15);
        assert!(svg("nope", AMBER).is_none());
    }
}
