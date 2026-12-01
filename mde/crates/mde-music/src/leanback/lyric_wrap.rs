//! Large lyrics over the Visual Stage (W1048): breaking a lyric line into centred lines that fit the picture, and choosing a type size
//! that keeps them readable from across the room. Pure, so it is tested without a window.

/// Break `text` at spaces into lines of at most `max_chars` characters (a single longer word keeps its own line, never cut).
pub fn wrap(text: &str, max_chars: usize) -> Vec<String> {
    let max = max_chars.max(8);
    let mut lines: Vec<String> = vec![];
    let mut cur = String::new();
    for w in text.split_whitespace() {
        if !cur.is_empty() && cur.chars().count() + 1 + w.chars().count() > max {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(w);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// The type size in pixels for `lines` lines in a picture `height` pixels tall: big for one or two lines, smaller as more are needed so
/// the block never takes more than about three quarters of the height, and never below a readable floor.
pub fn font_px(height: f64, lines: usize) -> f64 {
    let n = lines.max(1) as f64;
    let by_share = height * 0.75 / (n * 1.25);
    by_share.min(height * 0.16).max(14.0)
}

/// How many characters fit across a picture `width` pixels wide at type size `px` (bold sans is about 0.55 em per character).
pub fn max_chars(width: f64, px: f64) -> usize {
    ((width * 0.9) / (px * 0.55)).floor().max(8.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_broken_at_spaces_into_lines_that_fit_and_long_words_are_never_cut() {
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
        assert_eq!(wrap("short", 40), ["short"]);
        assert_eq!(wrap("   ", 40), Vec::<String>::new());
        assert_eq!(wrap("a supercalifragilisticexpialidocious b", 10), ["a", "supercalifragilisticexpialidocious", "b"]);
        assert!(wrap("the quick brown fox jumps over the lazy dog", 12).iter().all(|l| l.chars().count() <= 12));
    }

    #[test]
    fn the_type_is_large_for_few_lines_smaller_for_many_and_never_unreadable() {
        let one = font_px(300.0, 1);
        let four = font_px(300.0, 4);
        assert!((one - 48.0).abs() < 1e-9, "capped at 16 % of the height: {one}");
        assert!(four < one && four >= 14.0, "{four}");
        assert_eq!(font_px(50.0, 20), 14.0, "the floor");
        assert!(font_px(1080.0, 2) > font_px(540.0, 2), "bigger on a bigger picture");
        assert!(max_chars(800.0, 48.0) >= 8 && max_chars(800.0, 48.0) > max_chars(400.0, 48.0));
    }
}
