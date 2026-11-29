//! Font-GIS icons (Jean-Marc Viglino, https://viglino.github.io/font-gis/): an open icon font for
//! maps. The font is SIL OFL 1.1 and the icons CC BY 4.0, so the notice in
//! `mde/assets/fonts/FontGIS/NOTICE.txt` and an "About" credit must stay with it.

/// The font family name registered by `font-gis.ttf`.
pub const FAMILY: &str = "font-gis";

pub const EARTH: char = '\u{ea22}';
pub const EARTH_NORTH: char = '\u{ea29}';
pub const COMPASS: char = '\u{ea90}';
pub const COMPASS_ROSE_N: char = '\u{ea93}';
pub const POI: char = '\u{ea16}';
pub const POI_MAP: char = '\u{ead6}';
pub const LOCATION_ARROW: char = '\u{ea87}';
pub const SATELLITE: char = '\u{eb3a}';
pub const LAYERS: char = '\u{ea43}';
pub const WEATHER_MAP: char = '\u{eb0b}';
pub const ANTENNA: char = '\u{eb43}';

/// Pango markup for an icon followed by text: `icon_text(EARTH, "Western New York")`.
pub fn icon_text(icon: char, text: &str) -> String {
    format!("<span font_family=\"{FAMILY}\">{icon}</span>  {}", glib_escape(text))
}

fn glib_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Font Awesome Free (Classic Solid): the aircraft symbol. Points east (right), so rotate by
/// `track - 90` degrees to face the heading.
pub const FA_FAMILY: &str = "Font Awesome 6 Free";
pub const PLANE: char = '\u{f072}';

/// Font Awesome Free "city" (the centre of the map) and Font-GIS "poi-home" (the user's home pin).
pub const CITY: char = '\u{f64f}';
pub const POI_HOME: char = '\u{ea20}';

pub const CREDIT: &str = "Icons: Font-GIS (J.-M. Viglino), Font Awesome Free · CC BY 4.0  ·  Roads © OpenStreetMap contributors (ODbL)";

/// Rotation (radians) that turns the east-pointing plane glyph to a compass heading.
pub fn plane_rotation(track_deg: f64) -> f64 {
    (track_deg - 90.0).to_radians()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_in_the_private_use_area_the_font_uses_and_icon_text_escapes_the_text_for_markup() {
        // Merged from `icons_are_in_the_private_use_area_the_font_uses` and `icon_text_escapes_the_text_for_markup`; each runs in its own closure.
        (|| {
        for c in [EARTH, EARTH_NORTH, COMPASS, COMPASS_ROSE_N, POI, POI_MAP, LOCATION_ARROW, SATELLITE, LAYERS, WEATHER_MAP, ANTENNA] {
            assert!(('\u{ea00}'..='\u{ebff}').contains(&c), "{c:?}");
        }
    })();
        (|| {
        let m = icon_text(EARTH, "A & B <c>");
        assert!(m.contains("font_family=\"font-gis\""));
        assert!(m.ends_with("A &amp; B &lt;c&gt;"));
    })();
    }

    #[test]
    fn the_plane_glyph_points_east_so_north_is_minus_ninety_and_font_awesome_ships_with_its_licence_and_notice() {
        // Merged from `the_plane_glyph_points_east_so_north_is_minus_ninety` and `font_awesome_ships_with_its_licence_and_notice`; each runs in its own closure.
        (|| {
        assert!((plane_rotation(90.0)).abs() < 1e-9, "heading east needs no turn");
        assert!((plane_rotation(0.0) + std::f64::consts::FRAC_PI_2).abs() < 1e-9, "heading north turns it left a quarter");
        assert!((plane_rotation(180.0) - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        assert_eq!(PLANE as u32, 0xf072);
    })();
        (|| {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts/FontAwesomeFree");
        for f in ["fa-solid-900.ttf", "LICENSE.txt", "NOTICE.txt"] {
            assert!(dir.join(f).exists(), "{f}");
        }
    })();
    }

    #[test]
    fn the_bundled_font_and_its_licences_ship_together() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts/FontGIS");
        for f in ["font-gis.ttf", "NOTICE.txt", "LICENSE-OFL.md", "LICENSE-CC-BY.md"] {
            assert!(dir.join(f).exists(), "{f} must be bundled with the font");
        }
    }
}
