//! A small two-way question over the picture: "You already have this film" with your copy and the stream as the two answers.

use gtk::prelude::*;
use gtk4 as gtk;

const CSS: &str = "\
.lb-choice { background: rgba(8,10,13,0.96); border: 2px solid rgba(255,255,255,0.16); border-radius: 16px; padding: 36px 48px; } \
.lb-choice-head { font-size: 34px; font-weight: 700; color: #ffffff; } \
.lb-choice-sub { font-size: 24px; color: #ffb347; } \
.lb-choice-row { padding: 14px 24px; border-radius: 12px; background: rgba(255,255,255,0.07); } \
.lb-choice-row-focus { background: #ff9a1f; } \
.lb-choice-label { font-size: 28px; font-weight: 700; color: #ffffff; } \
.lb-choice-detail { font-size: 24px; color: #d0d0d0; } \
.lb-choice-row-focus .lb-choice-label, .lb-choice-row-focus .lb-choice-detail { color: #0b0d10; } \
.lb-choice-keys { font-size: 24px; color: #b8bec6; }";

pub struct ChoiceView {
    root: gtk::Box,
    head: gtk::Label,
    sub: gtk::Label,
    rows: Vec<(gtk::Box, gtk::Label, gtk::Label)>,
}

impl ChoiceView {
    pub fn new() -> Self {
        let css = gtk::CssProvider::new();
        css.load_from_string(CSS);
        if let Some(d) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&d, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 25);
        }
        let root = gtk::Box::new(gtk::Orientation::Vertical, 18);
        root.add_css_class("lb-choice");
        root.set_halign(gtk::Align::Center);
        root.set_valign(gtk::Align::Center);
        root.set_size_request(1100, -1);
        root.set_visible(false);
        let head = gtk::Label::new(None);
        head.add_css_class("lb-choice-head");
        head.set_xalign(0.0);
        let sub = gtk::Label::new(None);
        sub.add_css_class("lb-choice-sub");
        sub.set_xalign(0.0);
        root.append(&head);
        root.append(&sub);
        let mut rows = Vec::new();
        for _ in 0..2 {
            let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
            row.add_css_class("lb-choice-row");
            let label = gtk::Label::new(None);
            label.add_css_class("lb-choice-label");
            label.set_xalign(0.0);
            let detail = gtk::Label::new(None);
            detail.add_css_class("lb-choice-detail");
            detail.set_xalign(0.0);
            row.append(&label);
            row.append(&detail);
            root.append(&row);
            rows.push((row, label, detail));
        }
        let keys = gtk::Label::new(None);
        keys.set_markup(
            "<span foreground=\"#ff9a1f\" weight=\"bold\">Up / Down</span>  choose      <span foreground=\"#ff9a1f\" weight=\"bold\">OK</span>  play      <span foreground=\"#ff9a1f\" weight=\"bold\">Back</span>  cancel",
        );
        keys.add_css_class("lb-choice-keys");
        keys.set_xalign(0.0);
        root.append(&keys);
        Self { root, head, sub, rows }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn hide(&self) {
        self.root.set_visible(false);
    }

    /// `options` are (label, detail); `selected` is the highlighted one.
    pub fn show(&self, title: &str, sub: &str, options: &[(String, String)], selected: usize) {
        self.head.set_text(title);
        self.sub.set_text(sub);
        for (i, (row, label, detail)) in self.rows.iter().enumerate() {
            match options.get(i) {
                Some((l, d)) => {
                    row.set_visible(true);
                    label.set_text(l);
                    detail.set_text(d);
                    if i == selected {
                        row.add_css_class("lb-choice-row-focus");
                    } else {
                        row.remove_css_class("lb-choice-row-focus");
                    }
                }
                None => row.set_visible(false),
            }
        }
        self.root.set_visible(true);
    }
}
