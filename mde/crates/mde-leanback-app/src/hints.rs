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

/// Keys that have a Carbon icon: the same icons as the navigation row, shown in front of the key name.
fn icon_for(word: &str) -> Option<crate::icons::Icon> {
    use crate::icons::Icon;
    Some(match word {
        "Back" => Icon::Back,
        "Home" => Icon::Home,
        "Info" => Icon::Info,
        "Stop" => Icon::Stop,
        _ => return None,
    })
}

/// One piece of a hint line: plain text (key names still to be highlighted) or a key that carries an icon.
#[derive(Debug, PartialEq)]
enum Piece<'a> {
    Text(&'a str),
    Key(&'a str),
}

fn push_word<'a>(text: &'a str, out: &mut Vec<Piece<'a>>, start: &mut usize, ws: usize, we: usize) {
    if icon_for(&text[ws..we]).is_some() {
        if ws > *start {
            out.push(Piece::Text(&text[*start..ws]));
        }
        out.push(Piece::Key(&text[ws..we]));
        *start = we;
    }
}

/// Splits `text` at every key name that has an icon, so each can be drawn with its icon. Text between them is kept as is.
fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut word_start: Option<usize> = None;
    for (i, c) in text.char_indices() {
        let in_word = c.is_alphanumeric() || c == '\u{b1}';
        match (in_word, word_start) {
            (true, None) => word_start = Some(i),
            (false, Some(ws)) => {
                push_word(text, &mut out, &mut start, ws, i);
                word_start = None;
            }
            _ => {}
        }
    }
    if let Some(ws) = word_start {
        push_word(text, &mut out, &mut start, ws, text.len());
    }
    if start < text.len() {
        out.push(Piece::Text(&text[start..]));
    }
    out
}

/// A hint line with a small amber icon in front of the keys that have one (Back, Home, Info, Stop). Same words as [`label`].
pub fn row(text: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_halign(gtk::Align::Start);
    for piece in pieces(text) {
        match piece {
            Piece::Text(t) => row.append(&label(t)),
            Piece::Key(k) => {
                if let Some(icon) = icon_for(k) {
                    row.append(&crate::icons::picture(icon, 20, crate::icons::ACCENT));
                }
                row.append(&label(k));
            }
        }
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hi(k: &str) -> String {
        format!("<span foreground=\"#ff9a1f\" weight=\"bold\">{k}</span>")
    }

    #[test]
    fn keys_with_icons_split_the_line_and_the_rest_is_kept() {
        assert_eq!(pieces("OK chooses. Back closes."), vec![Piece::Text("OK chooses. "), Piece::Key("Back"), Piece::Text(" closes.")]);
        assert_eq!(pieces("Back"), vec![Piece::Key("Back")]);
        assert_eq!(pieces("Backward Home2"), vec![Piece::Text("Backward Home2")]);
        assert_eq!(pieces("Info or Stop"), vec![Piece::Key("Info"), Piece::Text(" or "), Piece::Key("Stop")]);
        assert_eq!(pieces("nothing here"), vec![Piece::Text("nothing here")]);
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
