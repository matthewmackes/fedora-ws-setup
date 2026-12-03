//! Draws the tour's spotlight card (W986). What it says is `nv::cameras::cards`; this gives it the broadcast
//! treatment (spec 6.4): a chamfered opaque card on the right that wipes in along its edge over 450 ms, a title
//! that types on, label/value lines that fade in one after another, a hairline leader to the subject at the
//! middle of the screen, and the stop's hazard colour or accent as its edge.

use super::{icons, rgba, ticker};
use gtk4 as gtk;
use gtk::{graphene, gsk, pango, prelude::*};
use nv::cameras::cards::Card;
use nv::cameras::lucide::Spec;
use nv::cameras::motion::{ease_out_cubic, type_on};
use nv::cameras::text;
use nv::cameras::theme::{self, c, Tint, Type, DUR_WIPE, TYPE_ON_MS_PER_CHAR};

/// Height of a sparkline at 1080p.
const SPARK_H: f64 = 44.0;

/// Width of the label column in a card line, at 1080p.
const LABEL_COL: f64 = 190.0;

/// A card on screen and when it appeared (frame-clock ms).
#[derive(Debug, Clone)]
pub struct CardView {
    pub card: Card,
    pub started_ms: u64,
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

/// The card's size at this output: wide enough for its widest line, tall for its lines and body.
pub fn size(ctx: &pango::Context, card: &Card, ty: Type) -> (f64, f64) {
    let pad = ty.space(2.0);
    let line_h = ty.px(theme::SZ_DATA + 12.0);
    let w = ty.px(520.0);
    let body_h = card.body.as_ref().map(|b| {
        let l = text::layout(ctx, b, &text::PROSE, ty.px(theme::SZ_PROSE - 2.0));
        l.set_width(((w - pad * 2.0) * pango::SCALE as f64) as i32);
        l.set_wrap(pango::WrapMode::WordChar);
        text::size_px(&l).1 + ty.space(1.0)
    });
    let spark_h = if card.spark.is_empty() { 0.0 } else { ty.px(SPARK_H + 22.0) };
    (w, pad * 2.0 + ty.px(48.0) + line_h * card.lines.len() as f64 + body_h.unwrap_or(0.0) + spark_h)
}

#[allow(clippy::too_many_arguments)]
pub fn draw(snap: &gtk::Snapshot, ctx: &pango::Context, view: &CardView, w: f64, h: f64, ty: Type, tint: Tint, now_ms: u64, below: f64) {
    let age = now_ms.saturating_sub(view.started_ms);
    let reveal = ease_out_cubic(age as f64 / DUR_WIPE as f64);
    if reveal <= 0.001 {
        return;
    }
    let ink = |hex: u32| tint.apply(c(hex));
    let edge = view.card.tint.map(|t| tint.apply(t)).unwrap_or(ink(theme::ACCENT));
    let (cw, ch) = size(ctx, &view.card, ty);
    let pad = ty.space(2.0);
    let top_bar = ty.px(64.0);
    let x = w - cw - ty.space(3.0);
    let y = top_bar + below + ty.space(3.0);

    // The leader from the card to the middle of the screen, where the map has flown to the subject.
    if view.card.focus.at.is_some() {
        let (sx, sy) = (w / 2.0, h / 2.0);
        let b = gsk::PathBuilder::new();
        b.move_to(x as f32, (y + ty.px(24.0)) as f32);
        b.line_to((sx + ty.px(18.0)) as f32, sy as f32);
        snap.append_stroke(&b.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(edge, 0.7 * reveal));
        snap.append_stroke(&{
            let r = gsk::PathBuilder::new();
            r.add_circle(&graphene::Point::new(sx as f32, sy as f32), ty.px(16.0) as f32);
            r.to_path()
        }, &gsk::Stroke::new((1.5 * ty.scale).max(1.0) as f32), &rgba(edge, 0.9 * reveal));
    }

    // The wipe: the card is revealed from its left edge to its right.
    snap.push_clip(&graphene::Rect::new((x - 2.0) as f32, (y - 2.0) as f32, (cw * reveal + 4.0) as f32, (ch + 4.0) as f32));
    let panel = chamfer(x, y, cw, ch, ty.chamfer_card());
    snap.append_fill(&panel, gsk::FillRule::Winding, &rgba(ink(theme::BG_PANEL), 1.0));
    snap.append_stroke(&panel, &gsk::Stroke::new(ty.hairline() as f32 * 1.5), &rgba(edge, 0.9));

    // Header: icon and the title typed on.
    let isz = ty.px(36.0);
    // A weather report card shows the owner's own weather artwork when it has been put in the icons folder.
    match icons::weather_art(view.card.icon) {
        Some(tex) => {
            let s = isz * 1.3;
            snap.append_texture(&tex, &graphene::Rect::new((x + pad + isz / 2.0 - s / 2.0) as f32, (y + pad + isz / 2.0 - s / 2.0) as f32, s as f32, s as f32));
        }
        None => icons::draw(snap, &Spec::new(view.card.icon, isz as u32, edge), x + pad + isz / 2.0, y + pad + isz / 2.0, 0.0),
    }
    let typed = type_on(&view.card.title, age.saturating_sub(120), TYPE_ON_MS_PER_CHAR);
    if !typed.is_empty() {
        let l = text::layout(ctx, typed, &text::CARD_TITLE, ty.px(theme::SZ_CARD_TITLE - 2.0));
        l.set_width(((cw - pad * 2.0 - isz - ty.space(1.0)) * pango::SCALE as f64) as i32);
        l.set_ellipsize(pango::EllipsizeMode::End);
        let (_, lh) = text::size_px(&l);
        snap.save();
        snap.translate(&graphene::Point::new((x + pad + isz + ty.space(1.0)) as f32, (y + pad + isz / 2.0 - lh / 2.0) as f32));
        snap.append_layout(&l, &rgba(edge, 1.0));
        snap.restore();
    }
    let rule = gsk::PathBuilder::new();
    rule.move_to((x + pad) as f32, (y + pad + isz + ty.space(1.0)) as f32);
    rule.line_to((x + cw - pad) as f32, (y + pad + isz + ty.space(1.0)) as f32);
    snap.append_stroke(&rule.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(edge, 0.35));

    // Lines fade in one after another.
    let line_h = ty.px(theme::SZ_DATA + 12.0);
    let mut ly = y + pad + ty.px(48.0);
    for (i, (label, value)) in view.card.lines.iter().enumerate() {
        let appear = ((age as f64 - 300.0 - i as f64 * 90.0) / 220.0).clamp(0.0, 1.0);
        if appear > 0.0 {
            let ll = text::layout(ctx, label, &text::LABEL, ty.px(theme::SZ_LABEL - 5.0));
            let (_, lh) = text::size_px(&ll);
            snap.save();
            snap.translate(&graphene::Point::new((x + pad) as f32, (ly + (line_h - lh) / 2.0) as f32));
            snap.append_layout(&ll, &rgba(ink(theme::TEXT_SECONDARY), appear));
            snap.restore();
            let vl = text::layout(ctx, value, &text::DATA, ty.px(theme::SZ_DATA - 2.0));
            vl.set_width(((cw - pad * 2.0 - ty.px(LABEL_COL)) * pango::SCALE as f64) as i32);
            vl.set_ellipsize(pango::EllipsizeMode::End);
            let (_, vh) = text::size_px(&vl);
            snap.save();
            snap.translate(&graphene::Point::new((x + pad + ty.px(LABEL_COL)) as f32, (ly + (line_h - vh) / 2.0 + (1.0 - appear) as f64 * 6.0) as f32));
            snap.append_layout(&vl, &rgba(ink(theme::TEXT_PRIMARY), appear));
            snap.restore();
        }
        ly += line_h;
    }
    if !view.card.spark.is_empty() {
        let appear = ((age as f64 - 300.0 - view.card.lines.len() as f64 * 90.0) / 300.0).clamp(0.0, 1.0);
        let (sw, sh) = (cw - pad * 2.0, ty.px(SPARK_H));
        let top = ly + ty.px(18.0);
        let ll = text::layout(ctx, &view.card.spark_label, &text::LABEL, ty.px(theme::SZ_LABEL - 7.0));
        snap.save();
        snap.translate(&graphene::Point::new((x + pad) as f32, ly as f32));
        snap.append_layout(&ll, &rgba(ink(theme::TEXT_SECONDARY), appear));
        snap.restore();
        let b = gsk::PathBuilder::new();
        for (i, (px, py)) in view.card.spark.iter().enumerate() {
            let (sx, sy) = ((x + pad + px * sw) as f32, (top + (1.0 - py) * sh) as f32);
            if i == 0 { b.move_to(sx, sy) } else { b.line_to(sx, sy) }
        }
        snap.append_stroke(&b.to_path(), &gsk::Stroke::new((ty.hairline() * 2.0) as f32), &rgba(edge, appear));
        if let Some((px, py)) = view.card.spark.last() {
            let d = ty.px(3.0);
            let (cx, cy) = (x + pad + px * sw, top + (1.0 - py) * sh);
            snap.append_color(&rgba(edge, appear), &graphene::Rect::new((cx - d) as f32, (cy - d) as f32, (d * 2.0) as f32, (d * 2.0) as f32));
        }
        ly += ty.px(SPARK_H + 22.0);
    }
    if let Some(body) = &view.card.body {
        let appear = ((age as f64 - 300.0 - view.card.lines.len() as f64 * 90.0) / 300.0).clamp(0.0, 1.0);
        let bl = text::layout(ctx, body, &text::PROSE, ty.px(theme::SZ_PROSE - 2.0));
        bl.set_width(((cw - pad * 2.0) * pango::SCALE as f64) as i32);
        bl.set_wrap(pango::WrapMode::WordChar);
        snap.save();
        snap.translate(&graphene::Point::new((x + pad) as f32, (ly + ty.space(0.5)) as f32));
        snap.append_layout(&bl, &rgba(ink(theme::TEXT_PRIMARY), appear));
        snap.restore();
    }
    snap.pop();
    let _ = (h, ticker::BAR_PX);
}
