//! Icons for where something comes from (Pluto, YouTube, Samsung, Tubi, Internet Archive, Jellyfin, MBO), used in place of the
//! text tags. They are plain one-colour symbols (a planet, a television, a building, a server, a ticket and the YouTube mark
//! already in the icon set), not the services' own logos. The text stays as the tooltip.

/// Which icon a source tag uses: `None` for a source with none.
pub fn slug(source: &str) -> Option<&'static str> {
    let s = source.to_lowercase();
    [("pluto", "pluto"), ("youtube", "youtube"), ("samsung", "samsung"), ("tubi", "tubi"), ("archive", "archive"), ("jellyfin", "jellyfin"), ("mbo", "mbo")].iter().find(|(k, _)| s.contains(k)).map(|(_, v)| *v)
}

/// Where the owner's own icon files go: `<slug>.svg` (pluto, youtube, samsung, tubi, archive, jellyfin, mbo) in this folder
/// replaces the built-in symbol. Any single-colour SVG works; it is drawn in the accent colour.
pub fn custom_dir() -> std::path::PathBuf {
    dirs::data_dir().unwrap_or_else(|| std::path::PathBuf::from(".")).join("mde").join("source-icons")
}

/// An owner-supplied icon, recoloured: the colour goes on the root element and any `fill`/`stroke` of black or `currentColor` is replaced.
pub fn custom_svg(slug: &str, color: &str) -> Option<String> {
    let raw = std::fs::read_to_string(custom_dir().join(format!("{slug}.svg"))).ok()?;
    recolour(&raw, color)
}

fn recolour(raw: &str, color: &str) -> Option<String> {
    if !raw.contains("<svg") {
        return None;
    }
    let mut out = raw.replace("fill=\"#000000\"", &format!("fill=\"{color}\"")).replace("fill=\"#000\"", &format!("fill=\"{color}\"")).replace("fill=\"black\"", &format!("fill=\"{color}\"")).replace("fill=\"currentColor\"", &format!("fill=\"{color}\"")).replace("stroke=\"#000000\"", &format!("stroke=\"{color}\"")).replace("stroke=\"currentColor\"", &format!("stroke=\"{color}\""));
    // Paths with no fill of their own take the root's.
    out = out.replacen("<svg ", &format!("<svg fill=\"{color}\" "), 1);
    Some(out)
}

/// The icon as an SVG in `color`: the owner's file when there is one, else the built-in symbol.
pub fn svg(slug: &str, color: &str) -> Option<String> {
    if let Some(s) = custom_svg(slug, color) {
        return Some(s);
    }
    let body = match slug {
        "pluto" => r#"<circle cx="16" cy="16" r="7" fill="C"/><ellipse cx="16" cy="16" rx="14" ry="4.5" transform="rotate(-20 16 16)" fill="none" stroke="C" stroke-width="2"/>"#.to_string(),
        "samsung" => r#"<rect x="3" y="6" width="26" height="17" rx="2" fill="none" stroke="C" stroke-width="2.4"/><path d="M11 28h10" stroke="C" stroke-width="2.4" stroke-linecap="round"/><path d="M13 11.5l7 3.5-7 3.5z" fill="C"/>"#.to_string(),
        "tubi" => r#"<rect x="3" y="11" width="26" height="17" rx="2" fill="none" stroke="C" stroke-width="2.4"/><path d="M10 3l6 7 6-7" fill="none" stroke="C" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/>"#.to_string(),
        "archive" => r#"<path d="M16 3L3 10v2h26v-2z" fill="C"/><rect x="6" y="14" width="3" height="10" fill="C"/><rect x="12" y="14" width="3" height="10" fill="C"/><rect x="17" y="14" width="3" height="10" fill="C"/><rect x="23" y="14" width="3" height="10" fill="C"/><rect x="3" y="26" width="26" height="3" fill="C"/>"#.to_string(),
        "jellyfin" => r#"<rect x="4" y="5" width="24" height="7" rx="1.5" fill="C"/><rect x="4" y="14" width="24" height="7" rx="1.5" fill="C"/><rect x="4" y="23" width="24" height="5" rx="1.5" fill="C"/>"#.to_string(),
        "mbo" => r#"<path d="M3 9h26v5a2.5 2.5 0 000 5v5H3v-5a2.5 2.5 0 000-5z" fill="C"/>"#.to_string(),
        "youtube" => {
            let raw = include_str!("../../mde-leanback-app/assets/icons/logo--youtube.svg");
            return Some(raw.replacen("<svg ", &format!("<svg fill=\"{color}\" "), 1));
        }
        _ => return None,
    };
    Some(format!("<svg xmlns=\"http://www.w3.org/2000/svg\" fill=\"{color}\" viewBox=\"0 0 32 32\">{}</svg>", body.replace("\"C\"", &format!("\"{color}\""))))
}

#[cfg(feature = "gtk")]
mod view {
    use gtk4 as gtk;
    use std::path::PathBuf;

    fn dir() -> PathBuf {
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("mde-leanback-source-icons")
    }

    fn file(slug: &str, color: &str) -> Option<PathBuf> {
        let path = dir().join(format!("{slug}-{}.svg", color.trim_start_matches('#')));
        if !path.exists() {
            std::fs::create_dir_all(dir()).ok()?;
            std::fs::write(&path, super::svg(slug, color)?).ok()?;
        }
        Some(path)
    }

    /// Show the source's icon in `img` (hidden when the source has none or is empty). Returns whether an icon is showing, so the
    /// caller can hide the text tag.
    pub fn set(img: &gtk::Image, source: &str, px: i32, color: &str) -> bool {
        use gtk::prelude::*;
        let shown = super::slug(source).and_then(|s| file(s, color));
        match shown {
            Some(path) => {
                img.set_from_file(Some(path));
                img.set_pixel_size(px);
                img.set_tooltip_text(Some(source));
                img.set_visible(true);
                true
            }
            None => {
                img.set_visible(false);
                false
            }
        }
    }
}

#[cfg(feature = "gtk")]
pub use view::set;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_source_name_finds_its_icon_and_unknowns_have_none() {
        for (name, want) in [("Pluto", "pluto"), ("PLUTO", "pluto"), ("YouTube", "youtube"), ("Samsung", "samsung"), ("Tubi", "tubi"), ("Internet Archive", "archive"), ("Jellyfin", "jellyfin"), ("MBO", "mbo")] {
            assert_eq!(slug(name), Some(want), "{name}");
        }
        assert_eq!(slug(""), None);
        assert_eq!(slug("Somewhere else"), None);
    }

    #[test]
    fn an_owner_supplied_svg_is_recoloured_and_a_non_svg_is_ignored() {
        let got = recolour("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><path fill=\"#000000\" d=\"M0 0h10v10z\"/><path d=\"M20 20h5v5z\"/></svg>", "#ff9a1f").unwrap();
        assert!(got.starts_with("<svg fill=\"#ff9a1f\" ") && got.contains("fill=\"#ff9a1f\" d=") && !got.contains("#000000"), "{got}");
        assert!(recolour("not an svg", "#fff").is_none());
    }

    #[test]
    fn every_icon_is_a_coloured_svg() {
        for s in ["pluto", "youtube", "samsung", "tubi", "archive", "jellyfin", "mbo"] {
            let v = svg(s, "#ff9a1f").unwrap();
            assert!(v.contains("<svg") && v.contains("#ff9a1f") && v.contains("</svg>") && !v.contains("\"C\""), "{s}");
        }
        assert!(svg("nope", "#fff").is_none());
    }
}
