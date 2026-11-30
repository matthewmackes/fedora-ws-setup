//! Draws the camera view (W996): the picture letterboxed on the left with a slow drift and a crossfade between
//! pictures, a right column with the camera's facts and a small picture-in-picture scope showing where it is,
//! and a plain line saying how fresh the picture is. What it shows is decided by `nv::cameras::camview`.

use super::{rgba, ticker};
use gtk4 as gtk;
use gtk::{gdk, graphene, gsk, pango, prelude::*};
use nv::cameras::camview::{self, Freshness};
use nv::cameras::geo::LatLon;
use nv::cameras::text;
use nv::cameras::theme::{self, c, Tint, Type, DUR_CROSSFADE};

/// The camera on screen: its facts, its pictures, and how its fetches are going.
pub struct CameraView {
    pub title: String,
    pub lines: Vec<(String, String)>,
    pub pos: LatLon,
    pub every_secs: f64,
    pub opened_ms: u64,
    pub tex: Option<gdk::Texture>,
    pub prev: Option<gdk::Texture>,
    /// When the current picture arrived (frame-clock ms) and its wall-clock time, for "updated N s ago".
    pub tex_ms: u64,
    pub tex_unix: Option<i64>,
    pub failures: u32,
}

impl CameraView {
    pub fn age_secs(&self, now_unix: i64) -> Option<f64> {
        self.tex_unix.map(|t| (now_unix - t).max(0) as f64)
    }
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

fn picture(snap: &gtk::Snapshot, tex: &gdk::Texture, bx: (f64, f64, f64, f64), scale: f64, opacity: f64) {
    let (x, y, w, h) = camview::fit(tex.width() as f64, tex.height() as f64, bx.2, bx.3);
    // The drift scales about the picture's centre, clipped to the picture so it never spills onto the bars.
    snap.push_clip(&graphene::Rect::new((bx.0 + x) as f32, (bx.1 + y) as f32, w as f32, h as f32));
    snap.push_opacity(opacity);
    let (cx, cy) = (bx.0 + x + w / 2.0, bx.1 + y + h / 2.0);
    snap.translate(&graphene::Point::new(cx as f32, cy as f32));
    snap.scale(scale as f32, scale as f32);
    snap.append_texture(tex, &graphene::Rect::new((-w / 2.0) as f32, (-h / 2.0) as f32, w as f32, h as f32));
    snap.pop();
    snap.pop();
}

#[allow(clippy::too_many_arguments)]
pub fn draw(snap: &gtk::Snapshot, ctx: &pango::Context, v: &CameraView, w: f64, h: f64, ty: Type, tint: Tint, now_ms: u64, now_unix: i64) {
    let ink = |hex: u32| tint.apply(c(hex));
    let top = ty.px(64.0);
    let bottom = h - ty.px(ticker::BAR_PX);
    let pad = ty.space(2.0);
    let area = (0.0, top, w, (bottom - top).max(1.0));
    snap.append_color(&rgba(ink(theme::BG_BASE), 1.0), &graphene::Rect::new(area.0 as f32, area.1 as f32, area.2 as f32, area.3 as f32));

    // The picture: 70 % of the width, with a margin.
    let col_w = (w * 0.28).max(ty.px(300.0));
    let pic_box = (pad, top + pad, w - col_w - pad * 3.0, area.3 - pad * 2.0);
    let age_ms = now_ms.saturating_sub(v.tex_ms);
    let drift = camview::drift(now_ms.saturating_sub(v.opened_ms));
    let fade = camview::crossfade(age_ms, DUR_CROSSFADE);
    if let Some(prev) = v.prev.as_ref().filter(|_| fade < 1.0) {
        picture(snap, prev, pic_box, drift, 1.0);
    }
    match &v.tex {
        Some(t) => picture(snap, t, pic_box, drift, if v.prev.is_some() { fade } else { 1.0 }),
        None => {
            let l = text::layout(ctx, "No picture yet", &text::LABEL, ty.px(theme::SZ_LABEL));
            let (lw, lh) = text::size_px(&l);
            snap.save();
            snap.translate(&graphene::Point::new((pic_box.0 + (pic_box.2 - lw) / 2.0) as f32, (pic_box.1 + (pic_box.3 - lh) / 2.0) as f32));
            snap.append_layout(&l, &rgba(ink(theme::TEXT_DIM), 1.0));
            snap.restore();
        }
    }
    snap.append_stroke(&chamfer(pic_box.0, pic_box.1, pic_box.2, pic_box.3, ty.chamfer_card()), &gsk::Stroke::new(ty.hairline() as f32), &rgba(ink(theme::ACCENT_DIM), 0.8));

    // The right column.
    let x = w - col_w - pad;
    let mut y = top + pad;
    let tl = text::layout(ctx, &v.title.to_uppercase(), &text::LABEL, ty.px(theme::SZ_LABEL + 2.0));
    tl.set_width(((col_w) * pango::SCALE as f64) as i32);
    tl.set_ellipsize(pango::EllipsizeMode::End);
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, y as f32));
    snap.append_layout(&tl, &rgba(ink(theme::ACCENT), 1.0));
    snap.restore();
    y += ty.px(40.0);
    let line_h = ty.px(theme::SZ_DATA + 12.0);
    for (label, value) in &v.lines {
        let ll = text::layout(ctx, label, &text::LABEL, ty.px(theme::SZ_LABEL - 5.0));
        snap.save();
        snap.translate(&graphene::Point::new(x as f32, y as f32));
        snap.append_layout(&ll, &rgba(ink(theme::TEXT_SECONDARY), 1.0));
        snap.restore();
        let vl = text::layout(ctx, value, &text::DATA, ty.px(theme::SZ_DATA - 2.0));
        vl.set_width(((col_w - ty.px(110.0)) * pango::SCALE as f64) as i32);
        vl.set_ellipsize(pango::EllipsizeMode::End);
        snap.save();
        snap.translate(&graphene::Point::new((x + ty.px(110.0)) as f32, y as f32));
        snap.append_layout(&vl, &rgba(ink(theme::TEXT_PRIMARY), 1.0));
        snap.restore();
        y += line_h;
    }

    // How fresh the picture is, in the state's colour.
    let fresh = camview::freshness(v.age_secs(now_unix), v.every_secs, v.failures);
    let col = match fresh {
        Freshness::Live | Freshness::Loading => theme::STATE_LIVE,
        Freshness::Stale => theme::STATE_STALE,
        Freshness::Down => theme::STATE_DOWN,
    };
    y += ty.px(8.0);
    let fl = text::layout(ctx, &fresh.label(v.age_secs(now_unix)), &text::DATA, ty.px(theme::SZ_DATA - 3.0));
    fl.set_width((col_w * pango::SCALE as f64) as i32);
    fl.set_wrap(pango::WrapMode::WordChar);
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, y as f32));
    snap.append_layout(&fl, &rgba(ink(col), 1.0));
    snap.restore();

    // The picture-in-picture scope: the 50-mile ring and a dot where the camera is, at the foot of the column.
    let side = (col_w * 0.6).min(ty.px(240.0));
    let (sx, sy) = (x + (col_w - side) / 2.0, bottom - pad - side);
    let ring = gsk::PathBuilder::new();
    ring.add_circle(&graphene::Point::new((sx + side / 2.0) as f32, (sy + side / 2.0) as f32), (side / 2.0) as f32);
    snap.append_stroke(&ring.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(ink(theme::ACCENT_DIM), 1.0));
    let inner = gsk::PathBuilder::new();
    inner.add_circle(&graphene::Point::new((sx + side / 2.0) as f32, (sy + side / 2.0) as f32), (side / 4.0) as f32);
    snap.append_stroke(&inner.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(ink(theme::ACCENT_DIM), 0.5));
    if let Some((dx, dy)) = camview::scope_dot(v.pos) {
        let r = ty.px(4.0);
        snap.append_color(&rgba(ink(theme::ACCENT), 1.0), &graphene::Rect::new((sx + dx * side - r) as f32, (sy + dy * side - r) as f32, (r * 2.0) as f32, (r * 2.0) as f32));
    }
}
