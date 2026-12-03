//! The WNY Now bottom sheet (W980–W982): an opaque panel with chamfered top corners that slides up over the
//! map (above the ticker), a strip of Lucide tab icons, and the current tab: the Menu's tile grid, or a list of
//! rows. What each tab lists is `nv::cameras::sheet_rows`; where the cursor is and how keys move it is
//! `nv::cameras::sheet`. This file only draws (spec 6.3).

use super::{icons, rgba, ticker};
use gtk4 as gtk;
use gtk::{graphene, gsk, pango, prelude::*};
use nv::cameras::lucide::Spec;
use nv::cameras::sheet::{Sheet, Tab, MENU, MENU_COLUMNS};
use nv::cameras::sheet_rows::{selectable, Row};
use nv::cameras::text;
use nv::cameras::theme::{self, c, Tint, Type};

/// The sheet's share of the window height (spec: 46 %).
pub const HEIGHT_SHARE: f64 = 0.46;

fn chamfer_top(x: f64, y: f64, w: f64, h: f64, k: f64) -> gsk::Path {
    let (x0, y0, x1, y1, k) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32, k as f32);
    let b = gsk::PathBuilder::new();
    b.move_to(x0 + k, y0);
    b.line_to(x1 - k, y0);
    b.line_to(x1, y0 + k);
    b.line_to(x1, y1);
    b.line_to(x0, y1);
    b.line_to(x0, y0 + k);
    b.close();
    b.to_path()
}

fn chamfer(x: f64, y: f64, w: f64, h: f64, k: f64) -> gsk::Path {
    let k = k.min(w / 2.0).min(h / 2.0) as f32;
    let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
    let b = gsk::PathBuilder::new();
    b.move_to(x0 + k, y0);
    b.line_to(x1 - k, y0);
    b.line_to(x1, y0 + k);
    b.line_to(x1, y1 - k);
    b.line_to(x1 - k, y1);
    b.line_to(x0 + k, y1);
    b.line_to(x0, y1 - k);
    b.line_to(x0, y0 + k);
    b.close();
    b.to_path()
}

fn text_at(snap: &gtk::Snapshot, ctx: &pango::Context, s: &str, face: &text::Face, size: f64, x: f64, y: f64, col: gtk::gdk::RGBA, max_w: Option<f64>) -> f64 {
    let l = text::layout(ctx, s, face, size);
    if let Some(mw) = max_w {
        l.set_width((mw * pango::SCALE as f64) as i32);
        l.set_ellipsize(pango::EllipsizeMode::End);
    }
    let (w, _) = text::size_px(&l);
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, y as f32));
    snap.append_layout(&l, &col);
    snap.restore();
    w
}

/// Which row to start the visible window at so the cursor row stays in view.
#[allow(dead_code)] // covered by unit tests; sheet draw will call it once scrolling lands
pub fn first_visible(cursor_row: usize, visible: usize, total: usize) -> usize {
    if total <= visible {
        return 0;
    }
    let start = cursor_row.saturating_sub(visible / 2);
    start.min(total - visible)
}

#[allow(clippy::too_many_arguments)]
pub fn draw(snap: &gtk::Snapshot, ctx: &pango::Context, sheet: &Sheet, rows: &[Row], w: f64, h: f64, ty: Type, tint: Tint, now_ms: u64) {
    let t = sheet.slide(now_ms);
    if t <= 0.002 {
        return;
    }
    let ink = |hex: u32| tint.apply(c(hex));
    let accent = ink(theme::ACCENT);
    let bar = ty.px(ticker::BAR_PX);
    let sheet_h = h * HEIGHT_SHARE;
    let bottom = h - bar;
    let top = bottom - sheet_h * t;
    let pad = ty.space(3.0);

    // The panel.
    let panel = chamfer_top(0.0, top, w, sheet_h + bar, ty.chamfer_card());
    snap.append_fill(&panel, gsk::FillRule::Winding, &rgba(ink(theme::BG_PANEL), 1.0));
    snap.append_stroke(&panel, &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, 0.55));

    // The tab strip: icons, the selected one raised with its name beside it.
    let strip = ty.px(54.0);
    let icon = ty.px(26.0);
    let mut x = pad;
    for tab in Tab::ALL {
        let selected = tab == sheet.tab();
        let label_w = if selected { text::measure(ctx, tab.title(), &text::LABEL, ty.px(theme::SZ_LABEL)) + ty.space(1.0) } else { 0.0 };
        let cell_w = icon + ty.space(2.0) + label_w;
        if selected {
            let tile = chamfer(x - ty.space(1.0), top + ty.space(0.8), cell_w + ty.space(1.0), strip - ty.space(1.6), ty.chamfer_tile());
            snap.append_fill(&tile, gsk::FillRule::Winding, &rgba(ink(theme::BG_PANEL_RAISED), 1.0));
            snap.append_stroke(&tile, &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, 0.7));
        }
        icons::draw(snap, &Spec::new(tab.icon(), icon as u32, if selected { accent } else { ink(theme::ACCENT_DIM) }), x + icon / 2.0, top + strip / 2.0, 0.0);
        if selected {
            let l = text::layout(ctx, tab.title(), &text::LABEL, ty.px(theme::SZ_LABEL));
            let (_, lh) = text::size_px(&l);
            snap.save();
            snap.translate(&graphene::Point::new((x + icon + ty.space(1.0)) as f32, (top + strip / 2.0 - lh / 2.0) as f32));
            snap.append_layout(&l, &rgba(accent, 1.0));
            snap.restore();
        }
        x += cell_w + ty.space(2.0);
    }
    let sep = gsk::PathBuilder::new();
    sep.move_to(0.0, (top + strip) as f32);
    sep.line_to(w as f32, (top + strip) as f32);
    snap.append_stroke(&sep.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, 0.25));

    let body_top = top + strip + ty.space(1.5);
    let body_h = bottom - body_top - ty.px(30.0); // room for the hint line
    match sheet.tab() {
        Tab::Menu => draw_menu(snap, ctx, sheet, w, body_top, body_h, pad, ty, tint),
        _ => draw_rows(snap, ctx, sheet, rows, w, body_top, body_h, pad, ty, tint),
    }

    // The hint line.
    let hint = "Left / Right  tabs   ·   Up / Down  choose   ·   OK  select   ·   Back  closes";
    text_at(snap, ctx, hint, &text::DATA, ty.px(theme::SZ_LABEL - 4.0), pad, bottom - ty.px(26.0), rgba(ink(theme::TEXT_DIM), 1.0), Some(w - pad * 2.0));
}

#[allow(clippy::too_many_arguments)]
fn draw_menu(snap: &gtk::Snapshot, ctx: &pango::Context, sheet: &Sheet, w: f64, top: f64, h: f64, pad: f64, ty: Type, tint: Tint) {
    let ink = |hex: u32| tint.apply(c(hex));
    let accent = ink(theme::ACCENT);
    let rows = MENU.len().div_ceil(MENU_COLUMNS);
    let gap = ty.space(1.5);
    let tw = (w - pad * 2.0 - gap * (MENU_COLUMNS as f64 - 1.0)) / MENU_COLUMNS as f64;
    let th = ((h - gap * (rows as f64 - 1.0)) / rows as f64).min(ty.px(120.0));
    for (i, item) in MENU.iter().enumerate() {
        let (col, row) = (i % MENU_COLUMNS, i / MENU_COLUMNS);
        let (x, y) = (pad + col as f64 * (tw + gap), top + row as f64 * (th + gap));
        let focused = sheet.cursor() == i;
        let tile = chamfer(x, y, tw, th, ty.chamfer_tile());
        snap.append_fill(&tile, gsk::FillRule::Winding, &rgba(ink(if focused { theme::BG_PANEL_RAISED } else { theme::BG_BASE }), 1.0));
        snap.append_stroke(&tile, &gsk::Stroke::new(if focused { ty.hairline() as f32 * 2.0 } else { ty.hairline() as f32 }), &rgba(accent, if focused { 1.0 } else { 0.3 }));
        let isz = ty.px(34.0);
        icons::draw(snap, &Spec::new(item.icon, isz as u32, if focused { accent } else { ink(theme::TEXT_PRIMARY) }), x + tw / 2.0, y + th * 0.38, 0.0);
        let l = text::layout(ctx, item.label, &text::LABEL, ty.px(theme::SZ_LABEL - 3.0));
        let (lw, lh) = text::size_px(&l);
        snap.save();
        snap.translate(&graphene::Point::new((x + (tw - lw.min(tw - 8.0)) / 2.0) as f32, (y + th * 0.68 - lh / 2.0) as f32));
        snap.append_layout(&l, &rgba(ink(theme::TEXT_PRIMARY), 1.0));
        snap.restore();
        if let Some(sc) = item.shortcut {
            let sl = text::layout(ctx, sc, &text::DATA, ty.px(theme::SZ_LABEL - 6.0));
            let (sw, sh) = text::size_px(&sl);
            snap.save();
            snap.translate(&graphene::Point::new((x + (tw - sw) / 2.0) as f32, (y + th * 0.86 - sh / 2.0) as f32));
            snap.append_layout(&sl, &rgba(ink(theme::TEXT_DIM), 1.0));
            snap.restore();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rows(snap: &gtk::Snapshot, ctx: &pango::Context, sheet: &Sheet, rows: &[Row], w: f64, top: f64, h: f64, pad: f64, ty: Type, tint: Tint) {
    let ink = |hex: u32| tint.apply(c(hex));
    let accent = ink(theme::ACCENT);
    let (row_h, head_h) = (ty.px(56.0), ty.px(34.0));
    let sel = selectable(rows);
    let cursor_row = sel.get(sheet.cursor()).copied().unwrap_or(0);
    // Find the first row to draw so the cursor row is in view.
    let mut first = 0;
    {
        let mut used = 0.0;
        let mut i = cursor_row as isize;
        let mut count = 0;
        // Walk back from the cursor, keeping about a third of the window above it.
        while i >= 0 && used < h / 3.0 {
            used += if rows[i as usize].heading { head_h } else { row_h };
            first = i as usize;
            i -= 1;
            count += 1;
        }
        let _ = count;
    }
    if rows.is_empty() {
        return;
    }
    let mut y = top;
    for (i, r) in rows.iter().enumerate().skip(first) {
        let rh = if r.heading { head_h } else { row_h };
        if y + rh > top + h + 1.0 {
            break;
        }
        if r.heading {
            text_at(snap, ctx, &r.title, &text::LABEL, ty.px(theme::SZ_LABEL - 4.0), pad, y + head_h - ty.px(theme::SZ_LABEL) - 2.0, rgba(ink(theme::ACCENT_DIM), 1.0), Some(w - pad * 2.0));
            y += rh;
            continue;
        }
        let focused = i == cursor_row;
        if focused {
            let tile = chamfer(pad - ty.space(1.0), y, w - pad * 2.0 + ty.space(2.0), rh - 4.0, ty.chamfer_tile());
            snap.append_fill(&tile, gsk::FillRule::Winding, &rgba(ink(theme::BG_PANEL_RAISED), 1.0));
            snap.append_stroke(&tile, &gsk::Stroke::new(ty.hairline() as f32 * 1.5), &rgba(accent, 0.9));
        }
        let tint_col = r.tint.map(|t| tint.apply(t)).unwrap_or(accent);
        let isz = ty.px(28.0);
        if let Some(name) = r.icon {
            icons::draw(snap, &Spec::new(name, isz as u32, tint_col), pad + isz / 2.0, y + rh / 2.0 - 2.0, 0.0);
        }
        let tx = pad + isz + ty.space(2.0);
        let vw = if r.value.is_empty() { 0.0 } else { text::measure(ctx, &r.value, &text::DATA, ty.px(theme::SZ_DATA)) + ty.space(2.0) };
        let avail = w - tx - pad - vw;
        text_at(snap, ctx, &r.title, &text::DATA, ty.px(theme::SZ_DATA), tx, y + ty.space(0.4), rgba(ink(theme::TEXT_PRIMARY), 1.0), Some(avail));
        if !r.detail.is_empty() {
            text_at(snap, ctx, &r.detail, &text::PROSE, ty.px(theme::SZ_PROSE - 5.0), tx, y + ty.px(theme::SZ_DATA) + ty.space(0.9), rgba(ink(theme::TEXT_SECONDARY), 1.0), Some(avail));
        }
        if !r.value.is_empty() {
            text_at(snap, ctx, &r.value, &text::DATA, ty.px(theme::SZ_DATA), w - pad - vw + ty.space(1.0), y + rh / 2.0 - ty.px(theme::SZ_DATA) * 0.75, rgba(r.tint.map(|t| tint.apply(t)).unwrap_or(ink(theme::TEXT_PRIMARY)), 1.0), None);
        }
        y += rh;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_keeps_the_cursor_row_in_view() {
        assert_eq!(first_visible(0, 5, 20), 0);
        assert_eq!(first_visible(2, 5, 20), 0);
        assert_eq!(first_visible(10, 5, 20), 8, "centred on the cursor");
        assert_eq!(first_visible(19, 5, 20), 15, "never past the end");
        assert_eq!(first_visible(3, 10, 6), 0, "everything fits");
    }
}
