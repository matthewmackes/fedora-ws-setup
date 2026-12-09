//! Home's detail panel and rail cues in the approved look: the entry's name in white bold (the same name the rail shows), one
//! short line in amber saying what it is, then a single key hint ("OK opens") instead of "Press OK" repeated in every line. The
//! "more" cues above and below the rail are small amber arrows lined up with the icons. The focused rail row is an amber ring on a
//! faint amber wash, as in Music. Wording is plain functions, tested
//! without a window.

use gtk::prelude::*;
use gtk4 as gtk;

/// The panel's title for a rail entry: what the rail itself calls it ("Streaming", not the internal "Live TV").
pub fn title(label: &str) -> &str {
    leanback::host::home::rail_display(label)
}

/// One short line saying what the entry is (no key instructions: the hint line carries those).
pub fn blurb(label: &str) -> &'static str {
    match label {
        "Movies" => "Your movie library.",
        "TV" => "Your TV shows and episodes.",
        "Live TV" => "Live channels from Pluto TV, with a guide and a live preview.",
        "YouTube" => "Your subscriptions and feed.",
        "Music" => "Your music library.",
        "Radio" => "Live radio stations.",
        "Podcasts" => "Your podcasts and new episodes.",
        "WNY Now" => "Western New York weather, cameras and the tour.",
        "Set up this TV" => "Welcome. Connect to your network and give this TV a name.",
        _ => "",
    }
}

/// The key hint under the line: what OK does here.
pub fn hint(label: &str) -> String {
    match label {
        "Set up this TV" => "OK starts".into(),
        "" => String::new(),
        _ => format!("OK opens {}   \u{b7}   Menu for Settings", title(label)),
    }
}

/// The hint while the focus is on the large update.
pub fn updates_hint_label() -> gtk::Label {
    let l = crate::hints::label("Left / Right steps through   \u{b7}   OK opens   \u{b7}   Back returns");
    l.add_css_class("lb-home-hint");
    l
}

/// The amber "more" cue above or below the rail.
pub fn more_text(up: bool) -> &'static str {
    if up {
        "\u{25B2}  more"
    } else {
        "\u{25BC}  more"
    }
}

/// Home-only styles. `scale` is the theme's (1.0 at 1080p).
pub fn css(scale: f64) -> String {
    let px = |v: f64| (v * scale).round() as i32;
    format!(
        // 1 blurb: calmer amber, roomier line height, readable measure. 2 hint: key-cap "OK", more air above it.
        ".lb-home-blurb {{ color: #ffb347; font-size: {f}px; margin-top: {mt}px; line-height: 1.35; text-shadow: 0 1px 6px rgba(0,0,0,0.6); }} \
         .lb-home-hint {{ margin-top: {ht}px; opacity: 1.0; }} \
         .lb-home-title-rule {{ min-height: {rule_h}px; min-width: {rule_w}px; background: #ff9a1f; border-radius: 999px; margin-top: {mt}px; }} \
         /* 3 rail rows: more padding, unfocused rows quieter so the focus reads at a glance, smooth focus change. */ \
         .lb-home-rail .lb-menu-item {{ min-height: {rh}px; padding: {rp}px {rx}px; opacity: 0.82; transition: background 140ms ease, box-shadow 140ms ease, opacity 140ms ease; }} \
         .lb-home-rail .lb-menu-item.lb-focused {{ opacity: 1; font-weight: 700; background: alpha(#ff9a1f, 0.14); box-shadow: inset 0 0 0 {ring}px #ff9a1f, 0 {sh}px {sh2}px alpha(black, 0.45); }} \
         /* 4 group divider between rail groups. */ \
         .lb-home-rail-rule {{ min-height: 1px; background: alpha(white, 0.10); margin: {rm}px {rx}px; }} \
         .lb-home-more {{ color: alpha(#ff9a1f, 0.85); font-size: {s}px; font-weight: 700; letter-spacing: 0.06em; margin-left: {ml}px; }} \
         /* 5 the Back pill is a quiet affordance on Home until the page is deeper. */ \
         .lb-back-pill {{ opacity: 1.0; }} \
         /* TV page: calmer shelves. Idle posters step back, art is rounded, the counter is a pill, focus eases in. */ \
         .lb-shelf-title {{ letter-spacing: 0.02em; }} \
         .lb-shelf-pos {{ background: alpha(white, 0.10); border-radius: 999px; padding: 1px 12px; }} \
         .lb-card {{ border-radius: 18px; transition: background 140ms ease, border-color 140ms ease; }} \
         .lb-card-art {{ border-radius: 12px; }} \
         .lb-poster-idle {{ opacity: 0.78; transition: opacity 140ms ease; }} \
         .lb-poster-pair {{ padding: 2px 4px; }} \
         .lb-card-focus {{ transform: scale(1.04); }} \
         .lb-empty-state {{ background: rgba(8,10,13,0.96); border-radius: 16px; border: 2px solid alpha(white, 0.16); padding: 28px 36px; }}",
        f = px(26.0),
        mt = px(6.0),
        ht = px(18.0),
        s = px(20.0),
        ring = px(3.0).max(2),
        ml = px(24.0),
        rule_h = px(4.0).max(3),
        rule_w = px(64.0),
        rh = px(52.0),
        rp = px(2.0),
        rx = px(14.0),
        sh = px(4.0),
        sh2 = px(16.0),
        rm = px(6.0),
    )
}

/// Install the Home styles for the display (once, at start). Above the theme (+10) and motion (+11), below the viewer's
/// look (+20), so high contrast keeps its own solid focus fill.
pub fn install(scale: f64) {
    let css_p = gtk::CssProvider::new();
    css_p.load_from_string(&css(scale));
    if let Some(d) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&d, &css_p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 15);
    }
}

/// The amber line under the title (wraps at a comfortable width rather than across the whole panel).
pub fn blurb_label(label: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(blurb(label)).xalign(0.0).wrap(true).max_width_chars(44).build();
    l.add_css_class("lb-home-blurb");
    l
}

/// The key hint line ("OK opens", with OK in amber bold).
pub fn hint_label(label: &str) -> gtk::Label {
    let l = crate::hints::label(&hint(label));
    l.add_css_class("lb-home-hint");
    l
}

/// The rail's "more" cue.
pub fn more_cue(up: bool) -> gtk::Label {
    let l = gtk::Label::builder().label(more_text(up)).xalign(0.0).build();
    l.add_css_class("lb-home-more");
    l
}

/// What the back pill says: the Back key's label, and whether a separate Home item is shown beside it.
/// On Home itself Back opens the Sleep / Restart / Power off prompt, so the pill says "Power"; one level in, Back is the way Home;
/// deeper, Back goes one page up and Home is offered next to it.
pub fn back_words(depth: usize) -> (&'static str, bool) {
    match depth {
        0 | 1 => ("Power", false),
        2 => ("Back to Home", false),
        _ => ("Back", true),
    }
}

/// The one back button: lower left, in the same place on every screen, in the approved panel look.
pub struct BackPill {
    root: gtk::Box,
    back_label: gtk::Label,
    back_icon: gtk::Image,
    power_icon: gtk::Image,
    home_item: gtk::Box,
}

impl BackPill {
    pub fn new(scale: f64) -> Self {
        let px = ((30.0 * scale).round() as i32).max(20);
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        root.add_css_class("lb-nav");
        root.add_css_class("lb-back-pill");
        root.set_valign(gtk::Align::Center);
        root.set_can_target(false);
        let back = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        back.add_css_class("lb-nav-item");
        let back_icon = crate::icons::picture(crate::icons::Icon::Back, px, crate::icons::ACCENT);
        let power_icon = crate::icons::picture(crate::icons::Icon::Power, px, crate::icons::ACCENT);
        back_icon.set_visible(false);
        back.append(&back_icon);
        back.append(&power_icon);
        let back_label = gtk::Label::new(Some("Back"));
        back_label.add_css_class("lb-nav-label");
        back.append(&back_label);
        let home_item = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        home_item.add_css_class("lb-nav-item");
        home_item.append(&crate::icons::picture(crate::icons::Icon::Home, px, crate::icons::ACCENT));
        let home_label = gtk::Label::new(Some("Home"));
        home_label.add_css_class("lb-nav-label");
        home_item.append(&home_label);
        root.append(&back);
        root.append(&home_item);
        root.set_visible(false);
        Self { root, back_label, back_icon, power_icon, home_item }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Show it (or not) for a screen `depth` deep.
    pub fn update(&self, depth: usize, visible: bool) {
        let (label, home) = back_words(depth);
        if self.back_label.text() != label {
            self.back_label.set_text(label);
        }
        let power = label == "Power";
        self.back_icon.set_visible(!power);
        self.power_icon.set_visible(power);
        self.home_item.set_visible(home);
        self.root.set_visible(visible);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAIL: &[&str] = &["Movies", "TV", "Live TV", "YouTube", "Music", "Radio", "Podcasts", "WNY Now", "Set up this TV"];

    #[test]
    fn the_title_is_the_name_the_rail_shows() {
        assert_eq!(title("Live TV"), "Streaming");
        assert_eq!(title("Radio"), "Digital Radio");
        assert_eq!(title("Movies"), "Movies");
    }

    #[test]
    fn every_rail_entry_has_a_short_line_and_no_key_instructions_in_it() {
        for l in RAIL {
            let b = blurb(l);
            assert!(!b.is_empty(), "{l} has a line");
            assert!(b.len() <= 64, "{l}: short enough for one or two lines");
            assert!(!b.contains("Press") && !b.contains("OK"), "{l}: the hint line carries the keys");
            assert!(!hint(l).is_empty(), "{l} has a hint");
        }
        assert_eq!(blurb("Something new"), "");
    }

    #[test]
    fn the_hint_names_ok_so_it_is_drawn_amber() {
        assert!(crate::hints::markup(&hint("Movies")).contains("weight=\"bold\">OK<"));
        assert_eq!(hint("Set up this TV"), "OK starts");
        assert_eq!(hint("Live TV"), "OK opens Streaming   \u{b7}   Menu for Settings");
        assert!(hint("Movies").starts_with("OK opens Movies"));
    }

    #[test]
    fn the_back_pill_says_where_back_goes() {
        assert_eq!(back_words(1), ("Power", false), "on Home Back opens the power prompt, so the pill says so");
        assert_eq!(back_words(2), ("Back to Home", false), "one level in, Back is the way Home");
        assert_eq!(back_words(4), ("Back", true), "deeper, Home is offered beside Back");
    }

    #[test]
    fn styles_scale_with_the_screen() {
        assert!(css(1.0).contains("font-size: 26px"));
        assert!(css(2.0).contains("font-size: 52px"));
        assert!(more_text(true).starts_with('\u{25B2}') && more_text(false).starts_with('\u{25BC}'));
    }
}
