//! Draws the key card and the hint line (W983). What they say comes from `nv::cameras::keycard`.

use super::{icons, rgba, ticker};
use gtk4 as gtk;
use gtk::{graphene, gsk, pango, prelude::*};
use nv::cameras::keycard::Entry;
use nv::cameras::lucide::Spec;
use nv::cameras::text;
use nv::cameras::theme::{self, c, Tint, Type};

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

/// The size the card needs for its entries, in px.
pub fn card_size(ctx: &pango::Context, entries: &[Entry], ty: Type) -> (f64, f64) {
    let size = ty.px(theme::SZ_LABEL - 3.0);
    let widest = entries.iter().map(|e| text::measure(ctx, &e.label, &text::MAP, size)).fold(0.0, f64::max);
    let row = ty.px(30.0);
    let pad = ty.space(1.5);
    (pad * 2.0 + ty.px(24.0) + ty.space(1.0) + widest, pad * 2.0 + row * entries.len() as f64)
}

/// Draw the key card (bottom right, above the ticker) and the hint line (bottom centre) at `opacity`.
#[allow(clippy::too_many_arguments)]
pub fn draw(snap: &gtk::Snapshot, ctx: &pango::Context, entries: &[Entry], hint: &str, w: f64, h: f64, ty: Type, tint: Tint, opacity: f64) {
    if opacity <= 0.01 {
        return;
    }
    snap.push_opacity(opacity);
    let ink = |hex: u32| tint.apply(c(hex));
    let accent = ink(theme::ACCENT);
    let bar = ty.px(ticker::BAR_PX);
    let margin = ty.space(2.0);
    let size = ty.px(theme::SZ_LABEL - 3.0);

    if !entries.is_empty() {
        let (cw, ch) = card_size(ctx, entries, ty);
        let (x, y) = (w - margin - cw, h - bar - margin - ch);
        let panel = chamfer(x, y, cw, ch, ty.chamfer_card());
        snap.append_fill(&panel, gsk::FillRule::Winding, &rgba(ink(theme::BG_PANEL), 0.96));
        snap.append_stroke(&panel, &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, 0.55));
        let pad = ty.space(1.5);
        let row = ty.px(30.0);
        for (i, e) in entries.iter().enumerate() {
            let cy = y + pad + row * i as f64 + row / 2.0;
            let col = e.tint.map(|t| tint.apply(t)).unwrap_or(ink(theme::TEXT_PRIMARY));
            icons::draw(snap, &Spec::new(e.icon, ty.px(22.0) as u32, col), x + pad + ty.px(12.0), cy, 0.0);
            let l = text::layout(ctx, &e.label, &text::MAP, size);
            let (_, lh) = text::size_px(&l);
            snap.save();
            snap.translate(&graphene::Point::new((x + pad + ty.px(24.0) + ty.space(1.0)) as f32, (cy - lh / 2.0) as f32));
            snap.append_layout(&l, &rgba(ink(theme::TEXT_PRIMARY), 1.0));
            snap.restore();
        }
    }

    // The hint line, centred, in a small pill.
    {
        let l = text::layout(ctx, hint, &text::MAP, size);
        let (tw, th) = text::size_px(&l);
        let (pw, ph) = (tw + ty.space(3.0), th + ty.space(1.2));
        let (x, y) = ((w - pw) / 2.0, h - bar - margin - ph);
        let pill = chamfer(x, y, pw, ph, ty.chamfer_tile());
        snap.append_fill(&pill, gsk::FillRule::Winding, &rgba(ink(theme::BG_PANEL), 0.94));
        snap.append_stroke(&pill, &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, 0.35));
        snap.save();
        snap.translate(&graphene::Point::new((x + ty.space(1.5)) as f32, (y + (ph - th) / 2.0) as f32));
        snap.append_layout(&l, &rgba(ink(theme::TEXT_SECONDARY), 1.0));
        snap.restore();
    }
    snap.pop();
}
