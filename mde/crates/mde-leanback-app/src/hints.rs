//! Key hints in the approved look: the name of a remote key in amber and bold, the rest in the quiet text, like the navigation icons and
//! the key lines on the film pages. One place turns any plain hint ("OK chooses. Back closes.") into that look.

use gtk::prelude::*;
use gtk4 as gtk;

/// The words that name a key on the remote. (`Play` is left out: it is mostly the action, as in "Green Play".)
const KEYS: &[&str] = &["OK", "Back", "Red", "Green", "Yellow", "Blue", "Info", "Stop", "Menu", "Home", "Up", "Down", "Left", "Right", "Channel", "Ch\u{b1}"];

/// Pango markup for `text` with every key name in amber bold. The rest is escaped as it is.
pub fn markup(text: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if word.is_empty() {
            return;
        }
        if KEYS.contains(&word.as_str()) {
            out.push_str("<span foreground=\"#ff9a1f\" weight=\"bold\">");
            out.push_str(&gtk::glib::markup_escape_text(word));
            out.push_str("</span>");
        } else {
            out.push_str(&gtk::glib::markup_escape_text(word));
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_alphanumeric() || c == '\u{b1}' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push_str(&gtk::glib::markup_escape_text(&c.to_string()));
        }
    }
    flush(&mut word, &mut out);
    out
}

/// A dim label carrying `text` with its key names highlighted.
pub fn label(text: &str) -> gtk::Label {
    let l = gtk::Label::builder().xalign(0.0).build();
    l.add_css_class("lb-dim");
    l.set_markup(&markup(text));
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hi(k: &str) -> String {
        format!("<span foreground=\"#ff9a1f\" weight=\"bold\">{k}</span>")
    }

    #[test]
    fn key_names_are_amber_and_the_rest_is_left_alone() {
        assert_eq!(markup("OK chooses. Back closes."), format!("{} chooses. {} closes.", hi("OK"), hi("Back")));
        assert_eq!(markup("Green Play  \u{b7}  Back returns"), format!("{} Play  \u{b7}  {} returns", hi("Green"), hi("Back")));
        assert_eq!(markup("Up/Down to pick"), format!("{}/{} to pick", hi("Up"), hi("Down")));
    }

    #[test]
    fn words_that_only_contain_a_key_name_are_not_highlighted_and_text_is_escaped() {
        assert_eq!(markup("Backup & Okay"), "Backup &amp; Okay");
        assert_eq!(markup("Ch\u{b1} live"), format!("{} live", hi("Ch\u{b1}")));
    }
}
