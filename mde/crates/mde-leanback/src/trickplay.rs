//! Seek-bar thumbnails (W1158). Jellyfin makes "trickplay" images: sheets (tiles) of small frames taken at a fixed
//! interval. Given the item's trickplay info and a position, this says which sheet to fetch and which cell of it to
//! show. Pure: parsing the info JSON, picking a resolution, locating a frame, building the URL path.
//!
//! Info shape (per resolution, keyed by thumbnail width): `Width`, `Height`, `TileWidth`, `TileHeight`
//! (cells per sheet across and down), `ThumbnailCount`, `Interval` (ms between frames).

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// Thumbnail size in pixels.
    pub width: u32,
    pub height: u32,
    /// Cells per sheet, across and down.
    pub tile_w: u32,
    pub tile_h: u32,
    pub count: u32,
    pub interval_ms: u64,
}

/// `{"320": {"Width":320, ...}, "160": {...}}`; entries that are incomplete or zero-sized are dropped. Sorted by width.
pub fn parse(json: &str) -> Vec<Info> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Vec::new() };
    let Some(map) = v.as_object() else { return Vec::new() };
    let mut out: Vec<Info> = map
        .values()
        .filter_map(|e| {
            let get = |k: &str| e[k].as_u64();
            let info = Info { width: get("Width")? as u32, height: get("Height")? as u32, tile_w: get("TileWidth")? as u32, tile_h: get("TileHeight")? as u32, count: get("ThumbnailCount")? as u32, interval_ms: get("Interval")? };
            (info.width > 0 && info.height > 0 && info.tile_w > 0 && info.tile_h > 0 && info.count > 0 && info.interval_ms > 0).then_some(info)
        })
        .collect();
    out.sort_by_key(|i| i.width);
    out
}

/// The resolution closest to `target` pixels wide (a 10-foot seek bar wants about 320); ties go to the larger.
pub fn pick(infos: &[Info], target: u32) -> Option<&Info> {
    infos.iter().min_by_key(|i| (i.width.abs_diff(target), std::cmp::Reverse(i.width)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// Which sheet image to fetch (0-based).
    pub sheet: u32,
    /// The cell inside it.
    pub col: u32,
    pub row: u32,
    /// Pixel rectangle of that cell in the sheet.
    pub x: u32,
    pub y: u32,
}

/// The cell for the frame at `position_ms`. Positions past the last frame show the last frame.
pub fn locate(i: &Info, position_ms: u64) -> Cell {
    let n = ((position_ms / i.interval_ms) as u32).min(i.count - 1);
    let per_sheet = i.tile_w * i.tile_h;
    let (sheet, in_sheet) = (n / per_sheet, n % per_sheet);
    let (col, row) = (in_sheet % i.tile_w, in_sheet / i.tile_w);
    Cell { sheet, col, row, x: col * i.width, y: row * i.height }
}

/// The server path of a sheet, relative to the server address. `item_id` must be a plain id (hex and dashes).
pub fn sheet_path(item_id: &str, width: u32, sheet: u32) -> Option<String> {
    let ok = !item_id.is_empty() && item_id.len() <= 64 && item_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    ok.then(|| format!("/Videos/{item_id}/Trickplay/{width}/{sheet}.jpg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{
      "320": {"Width":320,"Height":180,"TileWidth":10,"TileHeight":10,"ThumbnailCount":250,"Interval":10000,"Bandwidth":1},
      "160": {"Width":160,"Height":90,"TileWidth":10,"TileHeight":10,"ThumbnailCount":250,"Interval":10000,"Bandwidth":1},
      "640": {"Width":640,"Height":360,"TileWidth":5,"TileHeight":5,"ThumbnailCount":250,"Interval":10000},
      "bad": {"Width":0,"Height":0,"TileWidth":10,"TileHeight":10,"ThumbnailCount":1,"Interval":1},
      "short": {"Width":320}
    }"#;

    #[test]
    fn the_info_parses_sorted_and_drops_incomplete_entries() {
        let v = parse(JSON);
        assert_eq!(v.iter().map(|i| i.width).collect::<Vec<_>>(), [160, 320, 640]);
        assert!(parse("nope").is_empty() && parse("[]").is_empty() && parse("{}").is_empty());
    }

    #[test]
    fn the_resolution_closest_to_the_target_wins_and_ties_go_larger() {
        let v = parse(JSON);
        assert_eq!(pick(&v, 320).map(|i| i.width), Some(320));
        assert_eq!(pick(&v, 200).map(|i| i.width), Some(160), "40 away from 160, 120 from 320");
        assert_eq!(pick(&v, 240).map(|i| i.width), Some(320), "equidistant: the larger");
        assert_eq!(pick(&v, 5000).map(|i| i.width), Some(640));
        assert_eq!(pick(&[], 320), None);
    }

    #[test]
    fn a_position_maps_to_the_right_sheet_and_cell() {
        let i = &parse(JSON)[1]; // 320x180, 10x10 cells, one frame per 10 s
        let c = locate(i, 0);
        assert_eq!((c.sheet, c.col, c.row, c.x, c.y), (0, 0, 0, 0, 0));
        let c = locate(i, 35_000); // frame 3
        assert_eq!((c.sheet, c.col, c.row, c.x, c.y), (0, 3, 0, 960, 0));
        let c = locate(i, 125_000); // frame 12: second row, third column
        assert_eq!((c.sheet, c.col, c.row, c.x, c.y), (0, 2, 1, 640, 180));
        let c = locate(i, 1_000_000); // frame 100: the second sheet, first cell
        assert_eq!((c.sheet, c.col, c.row), (1, 0, 0));
        let c = locate(i, 1_050_000); // frame 105
        assert_eq!((c.sheet, c.col, c.row), (1, 5, 0));
    }

    #[test]
    fn past_the_end_shows_the_last_frame_and_never_panics() {
        let i = &parse(JSON)[1]; // 250 frames
        let last = locate(i, 999_999_999);
        assert_eq!((last.sheet, last.col, last.row), (2, 9, 4), "frame 249 = sheet 2, cell 49 (col 9, row 4)");
        let tiny = Info { width: 10, height: 10, tile_w: 1, tile_h: 1, count: 1, interval_ms: 1 };
        assert_eq!(locate(&tiny, 12345).sheet, 0);
    }

    #[test]
    fn only_plain_ids_make_a_path() {
        assert_eq!(sheet_path("abc-123", 320, 2).as_deref(), Some("/Videos/abc-123/Trickplay/320/2.jpg"));
        for bad in ["", "../etc", "a/b", "a b", "x?y=1", &"a".repeat(65)] {
            assert_eq!(sheet_path(bad, 320, 0), None, "{bad:?}");
        }
    }
}
