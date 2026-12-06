//! Music's own polish layer: styles that only the Music screens use (so Video and Settings keep the shared theme), and the small
//! pure helpers behind the wording of the list header. The look follows the approved panel style: amber focus ring, rounded
//! art, quiet numbers, pill badges. Installed after the shared theme (`enter`), tested through the screenshot gallery.

use ::leanback::theme::ACCENT;

/// The Music-only CSS. `small` and `font` are the shared theme's sizes in px.
pub fn css(font: f64, small: f64) -> String {
    format!(
        r#"
/* Lists (passes 1-6): the focused row is an amber ring on a faint amber wash, not a brown slab. */
.mu-row {{ padding: 6px 18px 6px 12px; margin: 2px 0; border-radius: 14px; background: alpha(white, 0.045); }}
.mu-row.lb-focused {{ background: alpha({ACCENT}, 0.14); outline: none; box-shadow: inset 0 0 0 3px {ACCENT}; }}
.mu-art {{ border-radius: 10px; }}
.mu-num {{ font-size: {small}px; color: alpha(white, 0.42); min-width: 2.4em; }}
.mu-row.lb-focused .mu-num {{ color: {ACCENT}; font-weight: 700; }}
.mu-badge {{ font-size: {small}px; font-weight: 700; color: {ACCENT}; padding: 0 12px; border-radius: 999px; border: 2px solid alpha({ACCENT}, 0.55); background: transparent; }}
.mu-head {{ margin-bottom: 6px; }}
.mu-count {{ font-size: {small}px; color: alpha(white, 0.6); }}
.mu-pos {{ font-size: {small}px; color: alpha(white, 0.5); }}
.mu-pos-now {{ color: {ACCENT}; font-weight: 700; }}
.mu-title-big {{ font-size: {font}px; }}
/* Now Playing (passes 11-19) */
.mu-art-empty {{ background-image: url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><path fill='%23ff9a1f' fill-opacity='0.55' d='M12 4v15.6A4.5 4.5 0 1 0 14 23V10l10-2v9.6A4.5 4.5 0 1 0 26 21V3z'/></svg>"); background-repeat: no-repeat; background-position: center; background-size: 34%; }}
.lb-progress trough {{ min-height: 10px; background: alpha(white, 0.2); border: none; border-radius: 999px; }}
.lb-progress progress {{ min-height: 10px; background: {ACCENT}; border: none; border-radius: 999px; }}
.mu-status {{ font-weight: 700; color: {ACCENT}; letter-spacing: 0.08em; }}
.mu-status-paused {{ color: alpha(white, 0.55); }}
.lb-osd.mu-osd {{ background-image: none; background: rgba(8,10,13,0.94); border: 2px solid alpha(white, 0.16); border-radius: 16px; padding: 14px 32px; }}
.mu-row.mu-row-tight {{ padding: 0 18px; margin: 1px 0; }}
.mu-tab-on {{ box-shadow: inset 0 -4px 0 {ACCENT}; border-radius: 0; }}
.mu-shelf {{ border-left: 6px solid {ACCENT}; padding-left: 14px; margin: 6px 0 4px 0; }}
.mu-more {{ font-size: {small}px; color: {ACCENT}; padding: 4px 18px; }}
.mu-play {{ padding: 10px; border-radius: 999px; background: alpha({ACCENT}, 0.16); box-shadow: inset 0 0 0 2px alpha({ACCENT}, 0.7); }}
"#
    )
}

/// The state chip's words: a glyph and the state.
pub fn status_text(playing: bool, nothing: bool) -> &'static str {
    match (nothing, playing) {
        (true, _) => "",
        (false, true) => "\u{25b6}  PLAYING",
        (false, false) => "\u{275a}\u{275a}  PAUSED",
    }
}

fn esc(t: &str) -> String {
    t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// "UP NEXT" in amber small caps, then the song, then the artist dim.
pub fn up_next_markup(title: &str, artist: &str) -> String {
    format!("<span foreground=\"{ACCENT}\" weight=\"bold\" size=\"smaller\" letter_spacing=\"1500\">UP NEXT</span>   <b>{}</b>  <span alpha=\"60%\">{}</span>", esc(title), esc(artist))
}

/// One queue line: a quiet number, the song, the artist dim.
pub fn queue_row_markup(n: usize, title: &str, artist: &str) -> String {
    format!("<span alpha=\"45%\">{n:>2}</span>   {}  <span alpha=\"60%\">{}</span>", esc(title), esc(artist))
}

/// "14 songs", "1 album": the line under a list's title.
pub fn count_label(kind: super::list::ListKind, n: usize) -> String {
    let (one, many) = match kind {
        super::list::ListKind::Albums => ("album", "albums"),
        super::list::ListKind::Tracks => ("song", "songs"),
    };
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "3 of 14" for the list's position, shown at the right of the header once the list is longer than the screen.
pub fn position_label(focus: usize, n: usize, visible: usize) -> Option<(String, String)> {
    (n > visible).then(|| (format!("{}", focus + 1), format!(" of {n}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::leanback::list::ListKind;

    #[test]
    fn the_header_counts_in_the_right_words() {
        assert_eq!(count_label(ListKind::Tracks, 1), "1 song");
        assert_eq!(count_label(ListKind::Tracks, 14), "14 songs");
        assert_eq!(count_label(ListKind::Albums, 1), "1 album");
        assert_eq!(count_label(ListKind::Albums, 0), "0 albums");
    }

    #[test]
    fn the_now_playing_words_and_markup_are_escaped_and_ordered() {
        assert_eq!(status_text(true, false), "\u{25b6}  PLAYING");
        assert_eq!(status_text(false, true), "");
        let m = up_next_markup("Fish & Chips <3", "A");
        assert!(m.contains("Fish &amp; Chips &lt;3") && m.find("UP NEXT") < m.find("Fish"));
        assert!(queue_row_markup(3, "x", "y").contains(" 3"));
    }

    #[test]
    fn the_position_shows_only_when_the_list_scrolls() {
        assert_eq!(position_label(2, 5, 7), None);
        assert_eq!(position_label(2, 14, 7), Some(("3".into(), " of 14".into())));
    }
}
