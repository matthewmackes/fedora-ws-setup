//! Marquee: a title too long for its box slides sideways while it is focused, so all of it can be read.
//! Pure: the window of text to show at a given step. The view calls it on a timer.

/// Steps the start of the title is held before it starts to move, and the end is held before it starts over.
pub const HOLD_STEPS: usize = 4;
/// Characters moved per step.
pub const STEP_CHARS: usize = 2;
/// Blank characters between the end of the title and its start coming round again.
const GAP: usize = 4;

/// Whether `text` needs scrolling in a box that shows `width_chars` characters.
pub fn needs_scroll(text: &str, width_chars: usize) -> bool {
    width_chars > 0 && text.chars().count() > width_chars
}

/// What to show at `step`: the start of the title for a moment, then a window sliding along it, then the end held, then round again.
pub fn window(text: &str, width_chars: usize, step: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if width_chars == 0 || chars.len() <= width_chars {
        return text.to_string();
    }
    let travel = chars.len() - width_chars;
    let moving = travel.div_ceil(STEP_CHARS);
    let cycle = HOLD_STEPS + moving + HOLD_STEPS + (GAP / STEP_CHARS).max(1);
    let s = step % cycle;
    let offset = if s < HOLD_STEPS {
        0
    } else if s < HOLD_STEPS + moving {
        ((s - HOLD_STEPS) * STEP_CHARS).min(travel)
    } else {
        travel
    };
    // The last stretch of the cycle shows the end, then the first stretch shows the start again.
    chars[offset..offset + width_chars].iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_title_never_moves() {
        assert!(!needs_scroll("Short", 10));
        assert_eq!(window("Short", 10, 99), "Short");
        assert_eq!(window("anything", 0, 3), "anything");
    }

    #[test]
    fn a_long_title_holds_its_start_slides_to_its_end_holds_it_and_starts_over() {
        let t = "0123456789ABCDEFGHIJ"; // 20 chars in a 10-char box: travel 10, 5 moving steps
        assert!(needs_scroll(t, 10));
        assert_eq!(window(t, 10, 0), "0123456789", "start held");
        assert_eq!(window(t, 10, HOLD_STEPS - 1), "0123456789");
        assert_eq!(window(t, 10, HOLD_STEPS + 1), "23456789AB", "sliding two characters a step");
        assert_eq!(window(t, 10, HOLD_STEPS + 5), "ABCDEFGHIJ", "the end is reached");
        assert_eq!(window(t, 10, HOLD_STEPS + 5 + 2), "ABCDEFGHIJ", "and held");
        let cycle = HOLD_STEPS + 5 + HOLD_STEPS + 2;
        assert_eq!(window(t, 10, cycle), "0123456789", "then round again");
        for s in 0..60 {
            assert_eq!(window(t, 10, s).chars().count(), 10, "always exactly the width at step {s}");
        }
    }

    #[test]
    fn it_counts_characters_not_bytes() {
        let t = "Café au lait — très long titre 🔴 live";
        let w = window(t, 12, 6);
        assert_eq!(w.chars().count(), 12);
    }
}
