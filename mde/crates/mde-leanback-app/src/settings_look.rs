//! The Settings page in two tones: the page and the category list in the dark tone, the rows on one raised slate panel, and a help
//! pane back in the dark tone with a slate edge. Rows are drawn by what they are: a switch for on/off, a chooser with arrows, a
//! chevron for something that opens or runs, a field for text, and plain dim text for a fact (which cannot be changed). Wording and
//! classes are plain functions; the widgets are thin.

use gtk::prelude::*;
use gtk4 as gtk;
use leanback::host::settings_view::Shape;

/// The raised panel tone and the dark page tone.
pub const SLATE: &str = "#1a2029";
pub const DARK: &str = "#0b0d10";

pub fn css(scale: f64) -> String {
    let px = |v: f64| (v * scale).round() as i32;
    format!(
        ".lb-set-panel {{ background: {SLATE}; border-radius: {r}px; border: 2px solid alpha(white, 0.14); padding: {p}px {px2}px; }} \
         .lb-set-title {{ font-size: {t}px; font-weight: 700; color: #ffffff; margin-bottom: {mb}px; }} \
         .lb-set-rule {{ min-height: 3px; min-width: {rw}px; background: #ff9a1f; border-radius: 999px; margin-bottom: {mb}px; }} \
         .lb-set-row {{ min-height: {rh}px; padding: 0 {rp}px; border-radius: {rr}px; }} \
         .lb-set-row-alt {{ background: alpha(white, 0.045); }} \
         .lb-set-row.lb-focused {{ background: alpha(#ff9a1f, 0.28); box-shadow: inset 0 0 0 {ring}px #ff9a1f; opacity: 1; }} \
         .lb-set-info .lb-set-label {{ color: alpha(white, 0.62); }} \
         .lb-set-info .lb-set-value {{ color: alpha(white, 0.82); }} \
         .lb-set-danger .lb-set-label {{ color: #ff8a80; }} \
         .lb-set-heading {{ background: transparent; min-height: {rh}px; margin-top: 6px; }} \
         .lb-set-heading .lb-set-label {{ color: #ff9a1f; font-weight: 700; letter-spacing: 2px; font-size: {ps}px; }} \
         .lb-set-chev {{ color: #ff9a1f; font-weight: 700; }} \
         .lb-set-pill {{ border-radius: 999px; padding: 1px {pp}px; font-weight: 700; font-size: {ps}px; }} \
         .lb-set-pill-on {{ background: #ff9a1f; color: #0b0d10; }} \
         .lb-set-pill-off {{ background: transparent; color: alpha(white, 0.75); border: 2px solid alpha(white, 0.35); }} \
         .lb-set-field {{ background: {DARK}; border: 2px solid alpha(white, 0.22); border-radius: {fr}px; padding: 1px {pp}px; }} \
         .lb-set-cat {{ border-left: {bar}px solid transparent; }} \
         .lb-set-cat-current {{ border-left-color: #ff9a1f; font-weight: 700; }} \
         .lb-set-help {{ background: {DARK}; border-radius: {r}px; border: 2px solid {SLATE}; padding: {p}px; }} \
         .lb-set-help-title {{ font-size: {t}px; font-weight: 700; color: #ffffff; }} \
         .lb-set-help-what {{ color: #ffb347; }} \
         .lb-set-help-label {{ font-weight: 700; letter-spacing: 2px; color: #ff9a1f; font-size: {ps}px; }}",
        r = px(16.0),
        p = px(18.0),
        px2 = px(14.0),
        t = px(30.0),
        mb = px(8.0),
        rw = px(64.0),
        rh = px(40.0),
        rp = px(14.0),
        rr = px(10.0),
        ring = px(3.0).max(2),
        pp = px(14.0),
        ps = px(20.0),
        fr = px(8.0),
        bar = px(5.0).max(3),
    )
}

/// Install the styles once, above the theme and Home's styles.
pub fn install(scale: f64) {
    let p = gtk::CssProvider::new();
    p.load_from_string(&css(scale));
    if let Some(d) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&d, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 16);
    }
}

/// The class names a row gets for its shape (tested without a window).
pub fn row_classes(shape: Shape, index: usize, focused: bool) -> Vec<&'static str> {
    let mut c = vec!["lb-menu-item", "lb-compact", "lb-set-row"];
    if index % 2 == 1 && shape != Shape::Heading {
        c.push("lb-set-row-alt");
    }
    if focused {
        c.push("lb-focused");
    }
    match shape {
        Shape::Info => c.push("lb-set-info"),
        Shape::Danger => c.push("lb-set-danger"),
        Shape::Heading => c.push("lb-set-heading"),
        _ => {}
    }
    c
}

/// The words a control shows for its value (`Choice` and `Slider` sit between arrows).
pub fn value_words(shape: Shape, value: &str) -> String {
    match shape {
        Shape::Toggle(true) => "On".into(),
        Shape::Toggle(false) => "Off".into(),
        Shape::Choice | Shape::Slider => value.to_string(),
        Shape::Text if value.is_empty() => "Not set".into(),
        _ => value.to_string(),
    }
}

fn chev(s: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.add_css_class("lb-set-chev");
    l
}

/// One Settings row drawn by what it is.
pub fn row(label: &str, shape: Shape, value: &str, focused: bool, index: usize) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    for c in row_classes(shape, index, focused) {
        b.add_css_class(c);
    }
    let l = gtk::Label::builder().label(label).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).build();
    l.add_css_class("lb-set-label");
    b.append(&l);
    let words = value_words(shape, value);
    match shape {
        Shape::Toggle(on) => {
            let p = gtk::Label::new(Some(&words));
            p.add_css_class("lb-set-pill");
            p.add_css_class(if on { "lb-set-pill-on" } else { "lb-set-pill-off" });
            b.append(&p);
        }
        Shape::Choice | Shape::Slider => {
            b.append(&chev("\u{2039}"));
            let v = gtk::Label::new(Some(&words));
            v.add_css_class("lb-set-value");
            b.append(&v);
            b.append(&chev("\u{203a}"));
        }
        Shape::Action | Shape::Danger => b.append(&chev("\u{203a}")),
        Shape::Text => {
            let f = gtk::Label::builder().label(&words).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(28).build();
            f.add_css_class("lb-set-field");
            if value.is_empty() {
                f.add_css_class("lb-dim");
            }
            b.append(&f);
        }
        Shape::Heading => {}
        Shape::Info => {
            let v = gtk::Label::builder().label(&words).xalign(1.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(34).build();
            v.add_css_class("lb-set-value");
            b.append(&v);
        }
    }
    b
}

/// The help pane for the focused row (or for the category when the focus is in the list).
pub fn help_pane(scale: f64, title: &str, what: &str, keys: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, (10.0 * scale) as i32);
    b.add_css_class("lb-set-help");
    b.set_width_request((400.0 * scale) as i32);
    b.set_valign(gtk::Align::Start);
    let head = gtk::Label::new(Some("ABOUT THIS SETTING"));
    head.set_xalign(0.0);
    head.add_css_class("lb-set-help-label");
    b.append(&head);
    let t = gtk::Label::builder().label(title).xalign(0.0).wrap(true).build();
    t.add_css_class("lb-set-help-title");
    b.append(&t);
    if !what.is_empty() {
        let w = gtk::Label::builder().label(what).xalign(0.0).wrap(true).max_width_chars(34).build();
        w.add_css_class("lb-set-help-what");
        b.append(&w);
    }
    // The key line wraps inside the pane (a long line used to push the pane off the right edge of the screen).
    let k = crate::hints::label(keys);
    k.set_wrap(true);
    k.set_max_width_chars(34);
    b.append(&k);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternate_rows_are_tinted_and_facts_and_dangers_are_marked() {
        assert!(!row_classes(Shape::Action, 0, false).contains(&"lb-set-row-alt"));
        assert!(row_classes(Shape::Action, 1, false).contains(&"lb-set-row-alt"));
        assert!(row_classes(Shape::Info, 2, false).contains(&"lb-set-info"));
        assert!(row_classes(Shape::Danger, 2, true).contains(&"lb-set-danger") && row_classes(Shape::Danger, 2, true).contains(&"lb-focused"));
    }

    #[test]
    fn values_are_worded_by_control() {
        assert_eq!(value_words(Shape::Toggle(true), "On"), "On");
        assert_eq!(value_words(Shape::Text, ""), "Not set");
        assert_eq!(value_words(Shape::Choice, "Auto"), "Auto");
    }

    #[test]
    fn the_two_tones_are_in_the_styles() {
        let c = css(1.0);
        assert!(c.contains(SLATE) && c.contains(DARK) && c.contains("lb-set-pill-on"));
    }
}
