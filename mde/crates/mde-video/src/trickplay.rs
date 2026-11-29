//! Trickplay: the scrubbing preview thumbnails a Jellyfin server generates (W726/W736).

use crate::model::Trickplay;
use serde_json::Value;

/// The frame width we prefer (small enough to fetch quickly, big enough to recognise a scene).
const PREFERRED_WIDTH: u32 = 320;

/// Read an item's `Trickplay` field: `{ "<mediaSourceId>": { "<width>": { Width, Height, TileWidth,
/// TileHeight, ThumbnailCount, Interval } } }`. Picks the first source and the width nearest 320.
pub fn parse(item: &Value) -> Option<Trickplay> {
    let (source_id, widths) = item["Trickplay"].as_object()?.iter().next()?;
    let (_, info) = widths.as_object()?.iter().filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, v))).min_by_key(|(w, _)| w.abs_diff(PREFERRED_WIDTH))?;
    let n = |k: &str| info[k].as_u64().map(|x| x as u32);
    let tp = Trickplay { source_id: source_id.clone(), width: n("Width")?, height: n("Height")?, tile_w: n("TileWidth")?, tile_h: n("TileHeight")?, count: n("ThumbnailCount")?, interval_ms: n("Interval")? };
    (tp.width > 0 && tp.height > 0 && tp.tile_w > 0 && tp.tile_h > 0 && tp.interval_ms > 0 && tp.count > 0).then_some(tp)
}

/// Where a moment sits: which sheet, and the column and row inside it.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Spot {
    pub sheet: u32,
    pub col: u32,
    pub row: u32,
}

/// The thumbnail covering `secs` (clamped to the last one).
pub fn locate(tp: &Trickplay, secs: f64) -> Spot {
    let idx = ((secs.max(0.0) * 1000.0) / tp.interval_ms as f64) as u32;
    let idx = idx.min(tp.count.saturating_sub(1));
    let per = tp.tile_w * tp.tile_h;
    let within = idx % per;
    Spot { sheet: idx / per, col: within % tp.tile_w, row: within / tp.tile_w }
}

pub fn sheet_path(item_id: &str, tp: &Trickplay, sheet: u32) -> String {
    format!("/Videos/{item_id}/Trickplay/{}/{sheet}.jpg?MediaSourceId={}", tp.width, tp.source_id)
}

/// Cut one frame out of a decoded sheet; RGBA bytes with its width and height.
pub fn crop(sheet_jpg: &[u8], tp: &Trickplay, spot: Spot) -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(sheet_jpg).ok()?.to_rgba8();
    let (x, y) = (spot.col * tp.width, spot.row * tp.height);
    if x + tp.width > img.width() || y + tp.height > img.height() {
        return None;
    }
    let frame = image::imageops::crop_imm(&img, x, y, tp.width, tp.height).to_image();
    Some((frame.into_raw(), tp.width, tp.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> Trickplay {
        Trickplay { source_id: "ms1".into(), width: 320, height: 180, tile_w: 10, tile_h: 10, count: 250, interval_ms: 10_000 }
    }

    #[test]
    fn the_servers_trickplay_field_is_parsed_picking_the_width_nearest_320_and_a_moment_maps_to_sheet_column_and_row() {
        // Merged from `the_servers_trickplay_field_is_parsed_picking_the_width_nearest_320` and `a_moment_maps_to_sheet_column_and_row`; each runs in its own closure.
        (|| {
        let v = serde_json::json!({"Trickplay": {"ms1": {
            "160": {"Width":160,"Height":90,"TileWidth":10,"TileHeight":10,"ThumbnailCount":250,"Interval":10000},
            "360": {"Width":360,"Height":202,"TileWidth":10,"TileHeight":10,"ThumbnailCount":250,"Interval":10000}}}});
        let tp = parse(&v).unwrap();
        assert_eq!((tp.source_id.as_str(), tp.width, tp.count), ("ms1", 360, 250), "360 is 40 from 320, 160 is 160 away");
        assert!(parse(&serde_json::json!({})).is_none() && parse(&serde_json::json!({"Trickplay": {}})).is_none());
        let bad = serde_json::json!({"Trickplay": {"m": {"320": {"Width":0,"Height":1,"TileWidth":1,"TileHeight":1,"ThumbnailCount":1,"Interval":1}}}});
        assert!(parse(&bad).is_none(), "a zero-sized sheet is unusable");
    })();
        (|| {
        let tp = info();
        assert_eq!(locate(&tp, 0.0), Spot { sheet: 0, col: 0, row: 0 });
        assert_eq!(locate(&tp, 25.0), Spot { sheet: 0, col: 2, row: 0 });
        assert_eq!(locate(&tp, 123.0), Spot { sheet: 0, col: 2, row: 1 }, "12th frame is row 1, col 2");
        assert_eq!(locate(&tp, 1000.0), Spot { sheet: 1, col: 0, row: 0 }, "frame 100 starts the second sheet");
        assert_eq!(locate(&tp, 99_999.0), Spot { sheet: 2, col: 9, row: 4 }, "past the end clamps to the last frame (249)");
        assert_eq!(locate(&tp, -5.0), Spot { sheet: 0, col: 0, row: 0 });
        assert_eq!(sheet_path("abc", &tp, 1), "/Videos/abc/Trickplay/320/1.jpg?MediaSourceId=ms1");
    })();
    }

    #[test]
    fn one_frame_is_cut_from_a_sheet_exactly() {
        // A 2x2 sheet of 4x3 frames, each frame a different solid colour.
        let tp = Trickplay { source_id: "m".into(), width: 4, height: 3, tile_w: 2, tile_h: 2, count: 4, interval_ms: 1000 };
        let colours = [[255u8, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 0]];
        let mut img = image::RgbImage::new(8, 6);
        for (i, c) in colours.iter().enumerate() {
            let (cx, cy) = ((i as u32 % 2) * 4, (i as u32 / 2) * 3);
            for y in 0..3 { for x in 0..4 { img.put_pixel(cx + x, cy + y, image::Rgb(*c)); } }
        }
        let mut jpg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img).write_to(&mut jpg, image::ImageFormat::Png).unwrap();
        let (px, w, h) = crop(jpg.get_ref(), &tp, locate(&tp, 2.0)).unwrap();
        assert_eq!((w, h, px.len()), (4, 3, 4 * 3 * 4));
        assert_eq!(&px[..4], &[0, 0, 255, 255], "frame 2 (bottom-left) is blue");
        let (px3, _, _) = crop(jpg.get_ref(), &tp, locate(&tp, 3.0)).unwrap();
        assert_eq!(&px3[..3], &[255, 255, 0], "frame 3 is yellow");
        assert!(crop(b"not an image", &tp, Spot { sheet: 0, col: 0, row: 0 }).is_none());
        assert!(crop(jpg.get_ref(), &tp, Spot { sheet: 0, col: 5, row: 5 }).is_none(), "outside the sheet");
    }
}
