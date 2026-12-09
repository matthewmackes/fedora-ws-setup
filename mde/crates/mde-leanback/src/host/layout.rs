//! The window's margins as a function of the screen size. A TV may cut off its edges (overscan), so content stays inside a
//! 5 % safe area, and the gaps scale with the screen like the fonts do (a fixed 48 px is a sliver on a 4K screen).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Margins {
    /// Left and right edge: 5 % of the width.
    pub edge_x: i32,
    /// Top edge: 5 % of the height.
    pub edge_y: i32,
    /// The gap between the menu and the panel beside it.
    pub gap: i32,
    /// Where the panel starts below the top edge (so its heading lines up under the menu's title).
    pub panel_top: i32,
    /// Space under the status strip.
    pub strip_bottom: i32,
}

/// Same reference as the fonts: 1080 px high is scale 1.0, clamped to 0.6-3.0.
pub fn margins(width: i32, height: i32) -> Margins {
    let scale = (height as f64 / 1080.0).clamp(0.6, 3.0);
    let edge_y = (height as f64 * 0.05).round() as i32;
    Margins { edge_x: (width as f64 * 0.05).round() as i32, edge_y, gap: (48.0 * scale).round() as i32, panel_top: edge_y + (48.0 * scale).round() as i32, strip_bottom: (edge_y as f64 / 2.0).round() as i32 }
}

/// How many list rows fit on screen at once on a screen `height` px high, once the heading, the two "more above / below"
/// lines, the status strip and the margins are counted. (A fixed 13 clipped the bottom rows of long pages on a 1080p TV.)
/// Row sizes scale with the screen exactly like the fonts and the theme's `row_h` do.
pub fn visible_rows(height: i32) -> usize {
    let scale = (height as f64 / 1080.0).clamp(0.6, 3.0);
    let m = margins(1920, height);
    let pitch = 64.0 * scale + 12.0; // a row plus the gap under it
    let heading = 28.0 * scale * 1.5 + 12.0;
    let notes = 2.0 * (22.0 * scale * 1.5 + 12.0);
    let footer = 28.0 * scale * 1.5 + m.strip_bottom as f64 + 12.0;
    let room = height as f64 - m.panel_top as f64 - heading - notes - footer - m.edge_y as f64;
    ((room / pitch).floor() as i64).clamp(4, 14) as usize
}

/// How many Home rail rows fit on a screen `height` px high: the rail rows are tighter than list rows (52 px plus a 4 px gap), and the
/// brand title, the four group dividers and the Back pill below are counted, so all eleven entries fit on a 1080p TV.
pub fn home_rail_rows(height: i32) -> usize {
    let scale = (height as f64 / 1080.0).clamp(0.6, 3.0);
    let m = margins(1920, height);
    let pitch = 56.0 * scale;
    let brand = 90.0 * scale;
    let dividers = 4.0 * 21.0 * scale;
    let footer = 80.0 * scale + m.strip_bottom as f64;
    let room = height as f64 - m.edge_y as f64 - brand - dividers - footer;
    ((room / pitch).floor() as i64).clamp(4, 14) as usize
}

/// Rows of the dense Settings list: a compact row (58 % of a normal one) with a 4 px gap, in the same room as [`visible_rows`].
pub fn settings_rows(height: i32) -> usize {
    let scale = (height as f64 / 1080.0).clamp(0.6, 3.0);
    let m = margins(1920, height);
    let pitch = 64.0 * scale * 0.58 + 4.0;
    let heading = 28.0 * scale * 1.5 + 12.0;
    let notes = 2.0 * (22.0 * scale * 1.5 + 12.0);
    let footer = 28.0 * scale * 1.5 + m.strip_bottom as f64 + 12.0;
    let room = height as f64 - m.panel_top as f64 - heading - notes - footer - m.edge_y as f64;
    ((room / pitch).floor() as i64).clamp(6, 24) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eleven_home_entries_fit_on_a_1080p_tv() {
        assert!(home_rail_rows(1080) >= 11);
        assert!(home_rail_rows(2160) >= 11, "4K scales the same way");
        assert!(home_rail_rows(540) >= 4);
    }

    #[test]
    fn margins_keep_content_inside_five_percent_and_scale_with_the_screen() {
        assert_eq!(margins(1920, 1080), Margins { edge_x: 96, edge_y: 54, gap: 48, panel_top: 102, strip_bottom: 27 });
        let (hd, uhd) = (margins(1280, 720), margins(3840, 2160));
        assert_eq!((hd.edge_x, hd.edge_y), (64, 36));
        assert_eq!((uhd.edge_x, uhd.edge_y, uhd.gap), (192, 108, 96), "a 4K screen gets twice the space");
        for (w, h) in [(1280, 720), (1366, 768), (1920, 1080), (2560, 1440), (3840, 2160)] {
            let m = margins(w, h);
            assert!(m.edge_x as f64 >= w as f64 * 0.049 && m.edge_y as f64 >= h as f64 * 0.049, "{w}x{h}: inside the 5 % safe area");
            assert!(m.panel_top > m.edge_y, "{w}x{h}: the panel starts below the top edge");
        }
        // A silly size never produces a negative or huge margin.
        let tiny = margins(100, 10);
        assert!(tiny.gap >= 28 && tiny.edge_x >= 0 && tiny.edge_y >= 0);
    }

    #[test]
    fn the_number_of_rows_follows_the_screen_and_always_leaves_room_for_the_footer() {
        assert_eq!(visible_rows(1080), 9, "1080p");
        assert_eq!(visible_rows(720), 8);
        assert_eq!(visible_rows(2160), 10);
        for h in [200, 480, 720, 768, 1080, 1440, 2160, 4320] {
            let r = visible_rows(h);
            assert!((4..=14).contains(&r), "{h}: {r}");
        }
        // The rows really do fit: rows + heading + notes + footer + margins never exceed the screen (1080p).
        let scale = 1.0;
        let m = margins(1920, 1080);
        let used = m.panel_top as f64 + 28.0 * scale * 1.5 + 12.0 + 2.0 * (22.0 * 1.5 + 12.0) + visible_rows(1080) as f64 * (64.0 + 12.0) + 28.0 * 1.5 + m.strip_bottom as f64 + 12.0 + m.edge_y as f64;
        assert!(used <= 1080.0, "{used}");
    }
}
