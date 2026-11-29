//! Source logos for the chyron's left-hand bug: pixel conversion and the fallback text badge. The picture
//! comes from the publisher's own RSS channel image (the one a feed offers for showing with its
//! headlines); an outlet with none gets a clean text badge with its name. Pure and tested.

/// Convert straight-alpha RGBA8 to cairo's ARGB32 (premultiplied, native little-endian B,G,R,A).
pub fn rgba_to_cairo_argb32(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for p in rgba.chunks_exact(4) {
        let a = p[3] as u32;
        let m = |c: u8| ((c as u32 * a + 127) / 255) as u8;
        out.extend_from_slice(&[m(p[2]), m(p[1]), m(p[0]), p[3]]);
    }
    out
}

/// The short name a text badge shows for a source: government sources in capitals, outlets as given.
pub fn badge_text(source: &str) -> String {
    match source {
        "NWS" => "NWS".into(),
        "NWS Marine" => "NWS MARINE".into(),
        "IPAWS" => "IPAWS".into(),
        s => s.to_string(),
    }
}

/// A badge's colour (r, g, b) for a source: a stable tint per outlet so each is recognisable without a logo.
pub fn badge_rgb(source: &str) -> (f64, f64, f64) {
    match source {
        "NWS" | "NWS Marine" => (0.10, 0.30, 0.60),
        "IPAWS" => (0.55, 0.12, 0.12),
        s => {
            let h = s.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
            let hue = (h % 360) as f64;
            // A muted, dark tint so white text reads on it.
            hsv_to_rgb(hue, 0.45, 0.45)
        }
    }
}

fn hsv_to_rgb(h: f64, s: f64, v: f64) -> (f64, f64, f64) {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 % 6 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r + m, g + m, b + m)
}

/// Fit a logo of `w`×`h` into a `box_h`-tall slot no wider than `max_w`, keeping its shape.
pub fn fit_logo(w: u32, h: u32, box_h: f64, max_w: f64) -> (f64, f64) {
    if w == 0 || h == 0 {
        return (0.0, 0.0);
    }
    let scale = (box_h / h as f64).min(max_w / w as f64);
    (w as f64 * scale, h as f64 * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_becomes_premultiplied_bgra_and_badges_name_government_sources_in_capitals_and_tint_outlets_stably() {
        // Merged from `rgba_becomes_premultiplied_bgra` and `badges_name_government_sources_in_capitals_and_tint_outlets_stably`; each runs in its own closure.
        (|| {
        // Opaque red stays red; half-transparent white is scaled; transparent is zero.
        let out = rgba_to_cairo_argb32(&[255, 0, 0, 255, 255, 255, 255, 128, 10, 20, 30, 0]);
        assert_eq!(&out[0..4], &[0, 0, 255, 255], "B,G,R,A order");
        assert_eq!(&out[4..8], &[128, 128, 128, 128], "premultiplied by alpha");
        assert_eq!(&out[8..12], &[0, 0, 0, 0]);
        assert_eq!(rgba_to_cairo_argb32(&[1, 2, 3]).len(), 0, "a partial pixel is dropped, not read past");
    })();
        (|| {
        assert_eq!(badge_text("NWS Marine"), "NWS MARINE");
        assert_eq!(badge_text("WIVB"), "WIVB");
        assert_eq!(badge_rgb("WKBW"), badge_rgb("WKBW"), "stable");
        assert_ne!(badge_rgb("WKBW"), badge_rgb("WGRZ"), "outlets differ");
        let (r, g, b) = badge_rgb("Buffalo News");
        assert!(r <= 0.5 && g <= 0.5 && b <= 0.5, "dark enough for white text: {r} {g} {b}");
        assert_eq!(badge_rgb("NWS"), (0.10, 0.30, 0.60));
    })();
    }

    #[test]
    fn logos_fit_the_slot_without_distortion() {
        let (w, h) = fit_logo(300, 300, 30.0, 120.0);
        assert!((w - 30.0).abs() < 1e-9 && (h - 30.0).abs() < 1e-9);
        let (w, h) = fit_logo(600, 100, 30.0, 120.0);
        assert!((w - 120.0).abs() < 1e-9 && (h - 20.0).abs() < 1e-9, "a wide logo is limited by the width");
        assert_eq!(fit_logo(0, 10, 30.0, 120.0), (0.0, 0.0));
    }
}
