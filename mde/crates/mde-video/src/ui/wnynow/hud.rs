//! The WNY Now top HUD (W978): an opaque bar across the top with the wordmark, clock, weather, sun arc, the
//! alert pill and the layer-health icons, plus small counts at the bottom-left. What it says is decided by
//! `nv::cameras::hud`; this only draws it (spec 6.1). Icons replace labels: the names appear in the key card.

use super::{icons, rgba, ticker};
use chrono::NaiveDateTime;
use gtk4 as gtk;
use gtk::{graphene, gsk, pango, prelude::*};
use nv::cameras::hud::{self, Health, Pill};
use nv::cameras::lucide::Spec;
use nv::cameras::text;
use nv::cameras::theme::{self, c, Tint, Type};
use nv::cameras::weather::Conditions;

/// Everything the HUD shows, gathered by the caller.
#[derive(Debug, Clone)]
pub struct HudData {
    /// Local wall-clock time.
    pub now: NaiveDateTime,
    /// (sunrise, sunset) in minutes after local midnight, when the sun rises and sets today.
    pub sun: Option<(f64, f64)>,
    pub night: bool,
    pub conditions: Option<Conditions>,
    pub pill: Pill,
    /// One per entry of `hud::LAYERS`.
    pub health: Vec<Health>,
    /// Planes, border crossings and cameras in view.
    pub counts: (usize, usize, usize),
    /// The one-line situation summary (W992); empty draws nothing.
    pub summary: String,
}

fn chamfer(x: f64, y: f64, w: f64, h: f64, k: f64) -> gsk::Path {
    let k = k.min(w / 2.0).min(h / 2.0);
    let b = gsk::PathBuilder::new();
    let (x0, y0, x1, y1, k) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32, k as f32);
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

/// Draw `s` with its top-left at (x, y); returns the width drawn.
fn text_at(snap: &gtk::Snapshot, ctx: &pango::Context, s: &str, face: &text::Face, size: f64, x: f64, y: f64, col: gtk::gdk::RGBA) -> f64 {
    let l = text::layout(ctx, s, face, size);
    let (w, _) = text::size_px(&l);
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, y as f32));
    snap.append_layout(&l, &col);
    snap.restore();
    w
}

/// A value with its smaller, dimmer unit after it ("48" "°F"); returns the total width.
fn value_unit(snap: &gtk::Snapshot, ctx: &pango::Context, value: &str, unit: &str, face: &text::Face, size: f64, x: f64, y: f64, ink: theme::Rgb, tint: Tint) -> f64 {
    let vw = text_at(snap, ctx, value, face, size, x, y, rgba(ink, 1.0));
    let usz = size * theme::UNIT_SIZE;
    let uw = text_at(snap, ctx, unit, &text::DATA, usz, x + vw + 2.0, y + size * 0.18, rgba(tint.apply(c(theme::TEXT_SECONDARY)), theme::UNIT_ALPHA + 0.3));
    vw + 2.0 + uw
}

/// What a changed temperature shows: the underline flash, the arrow, and the digits rolling (a tested `digit_roll`).
#[derive(Debug, Clone, Default)]
pub struct TempFx {
    pub flash: f64,
    pub arrow: Option<nv::cameras::motion::Trend>,
    /// The old and new text and how long ago it changed (ms), while the roll runs.
    pub roll: Option<(String, String, u64)>,
}

/// A value whose changed digits roll: each differing position slides the old digit up and out and the new one up from below.
#[allow(clippy::too_many_arguments)]
fn value_unit_roll(snap: &gtk::Snapshot, ctx: &pango::Context, old: &str, new: &str, elapsed_ms: u64, unit: &str, face: &text::Face, size: f64, x: f64, y: f64, ink: theme::Rgb, tint: Tint) -> f64 {
    let rolls = nv::cameras::motion::digit_roll(old, new, elapsed_ms, theme::DUR_ROLL);
    let total = text::measure(ctx, new, face, size);
    let mut done = String::new();
    snap.push_clip(&graphene::Rect::new(x as f32, (y - size * 0.1) as f32, (total + 4.0) as f32, (size * 1.5) as f32));
    for r in &rolls {
        let cx = x + text::measure(ctx, &done, face, size);
        if r.t >= 1.0 || r.from == r.to {
            text_at(snap, ctx, &r.to.to_string(), face, size, cx, y, rgba(ink, 1.0));
        } else {
            text_at(snap, ctx, &r.from.to_string(), face, size, cx, y - r.t * size, rgba(ink, 1.0 - r.t));
            text_at(snap, ctx, &r.to.to_string(), face, size, cx, y + (1.0 - r.t) * size, rgba(ink, r.t));
        }
        done.push(r.to);
    }
    snap.pop();
    let usz = size * theme::UNIT_SIZE;
    let uw = text_at(snap, ctx, unit, &text::DATA, usz, x + total + 2.0, y + size * 0.18, rgba(tint.apply(c(theme::TEXT_SECONDARY)), theme::UNIT_ALPHA + 0.3));
    total + 2.0 + uw
}

/// `temp_fx`: the temperature's change flash (1.0 at the change, 0.0 after) and the arrow to show for a minute after it.
#[allow(clippy::too_many_arguments)]
pub fn draw(snap: &gtk::Snapshot, ctx: &pango::Context, w: f64, h: f64, ty: Type, tint: Tint, d: &HudData, show_counts: bool, temp_fx: &TempFx) {
    let bar = ty.px(64.0);
    let pad = ty.space(3.0);
    let ink = |hex: u32| tint.apply(c(hex));
    let accent = ink(theme::ACCENT);
    let primary = ink(theme::TEXT_PRIMARY);
    // The bar: opaque panel with a hairline under it.
    snap.append_color(&rgba(ink(theme::BG_PANEL), 1.0), &graphene::Rect::new(0.0, 0.0, w as f32, bar as f32));
    let line = gsk::PathBuilder::new();
    line.move_to(0.0, bar as f32);
    line.line_to(w as f32, bar as f32);
    snap.append_stroke(&line.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, theme::LINE_HAIR_ALPHA));
    let mid = bar / 2.0;
    let mut x = pad;

    // Wordmark.
    let word = text::layout(ctx, "WNY NOW", &text::CARD_TITLE, ty.px(theme::SZ_CARD_TITLE - 4.0));
    let (ww, wh) = text::size_px(&word);
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, (mid - wh / 2.0) as f32));
    snap.append_layout(&word, &rgba(accent, 1.0));
    snap.restore();
    x += ww + ty.space(3.0);

    // Clock and date.
    let big = ty.px(theme::SZ_HUD_BIG * 0.85);
    let clock = hud::clock_text(&d.now);
    let cl = text::layout(ctx, &clock, &text::HUD_BIG, big);
    let (cw, ch) = text::size_px(&cl);
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, (mid - ch / 2.0) as f32));
    snap.append_layout(&cl, &rgba(primary, 1.0));
    snap.restore();
    x += cw + ty.space(1.0);
    let date = hud::date_text(&d.now);
    let dl = text::layout(ctx, &date, &text::LABEL, ty.px(theme::SZ_LABEL - 4.0));
    let (dw, dh) = text::size_px(&dl);
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, (mid - dh / 2.0) as f32));
    snap.append_layout(&dl, &rgba(ink(theme::TEXT_SECONDARY), 1.0));
    snap.restore();
    x += dw + ty.space(4.0);

    // Weather: icon, temperature, wind arrow and speed.
    if let Some(cond) = &d.conditions {
        let icon_px = ty.px(34.0) as u32;
        icons::draw(snap, &Spec::new(hud::weather_icon(&cond.summary, d.night), icon_px, primary), x + icon_px as f64 / 2.0, mid, 0.0);
        x += icon_px as f64 + ty.space(1.0);
        if let Some((v, u)) = hud::temperature(cond) {
            let tw = match &temp_fx.roll {
                Some((old, new, elapsed)) if *elapsed < theme::DUR_ROLL as u64 => value_unit_roll(snap, ctx, old, new, *elapsed, u, &text::HUD_BIG, big, x, mid - big * 0.72, primary, tint),
                _ => value_unit(snap, ctx, &v, u, &text::HUD_BIG, big, x, mid - big * 0.72, primary, tint),
            };
            // A changed reading: an underline that fades over 600 ms, and an arrow for a minute.
            if temp_fx.flash > 0.0 {
                let y = mid + big * 0.55;
                snap.append_color(&rgba(accent, temp_fx.flash), &graphene::Rect::new(x as f32, y as f32, tw as f32, (ty.hairline() * 2.0) as f32));
            }
            x += tw + ty.space(0.5);
            if let Some(t) = temp_fx.arrow {
                let a = text::layout(ctx, if t == nv::cameras::motion::Trend::Up { "▲" } else { "▼" }, &text::LABEL, ty.px(theme::SZ_LABEL - 3.0));
                let (aw, ah) = text::size_px(&a);
                snap.save();
                snap.translate(&graphene::Point::new(x as f32, (mid - ah / 2.0) as f32));
                snap.append_layout(&a, &rgba(accent, 0.9));
                snap.restore();
                x += aw;
            }
            x += ty.space(1.5);
        }
        if let Some((v, u, from)) = hud::wind(cond) {
            let arrow = ty.px(22.0) as u32;
            let rot = cond.wind_from_deg.map(hud::wind_arrow_deg).unwrap_or(0.0) as f32;
            icons::draw(snap, &Spec::new("navigation-2", arrow, accent).alpha(0.95), x + arrow as f64 / 2.0, mid, rot);
            x += arrow as f64 + ty.space(0.5);
            let sz = ty.px(theme::SZ_DATA - 2.0);
            let ww = value_unit(snap, ctx, &v, u, &text::DATA, sz, x, mid - sz * 0.72, primary, tint);
            x += ww + 4.0;
            if !from.is_empty() {
                x += text_at(snap, ctx, from, &text::LABEL, ty.px(theme::SZ_LABEL - 4.0), x, mid - ty.px(theme::SZ_LABEL - 4.0) * 0.7, rgba(ink(theme::TEXT_SECONDARY), 1.0));
            }
            x += ty.space(3.0);
        }
    }

    // The sun arc: a small semicircle with the sun on it by day, the moon at night.
    {
        let (aw, ah) = (ty.px(60.0), ty.px(26.0));
        let (ax, ay) = (x, mid + ah / 2.0);
        let arc = gsk::PathBuilder::new();
        for i in 0..=24 {
            let (fx, fy) = hud::sun_arc_point(i as f64 / 24.0);
            let (px, py) = (ax + fx * aw, ay - fy * ah);
            if i == 0 {
                arc.move_to(px as f32, py as f32);
            } else {
                arc.line_to(px as f32, py as f32);
            }
        }
        let horizon = gsk::PathBuilder::new();
        horizon.move_to((ax - 4.0) as f32, ay as f32);
        horizon.line_to((ax + aw + 4.0) as f32, ay as f32);
        let st = gsk::Stroke::new(ty.hairline() as f32);
        snap.append_stroke(&horizon.to_path(), &st, &rgba(ink(theme::TEXT_DIM), 0.8));
        let dash = gsk::Stroke::new(ty.hairline() as f32);
        dash.set_dash(&[3.0 * ty.scale as f32, 3.0 * ty.scale as f32]);
        snap.append_stroke(&arc.to_path(), &dash, &rgba(ink(theme::TEXT_DIM), 0.9));
        let minute = chrono::Timelike::hour(&d.now) as f64 * 60.0 + chrono::Timelike::minute(&d.now) as f64;
        match hud::sun_arc(minute, d.sun) {
            Some(f) => {
                let (fx, fy) = hud::sun_arc_point(f);
                icons::draw(snap, &Spec::new("sun", ty.px(18.0) as u32, ink(theme::STATE_STALE)), ax + fx * aw, ay - fy * ah - ty.px(5.0), 0.0);
            }
            None => icons::draw(snap, &Spec::new("moon", ty.px(18.0) as u32, ink(theme::TEXT_SECONDARY)), ax + aw / 2.0, ay - ah * 0.6, 0.0),
        }
        x += aw + ty.space(4.0);
    }

    // Right side, built from the edge inwards: the layer-health icons, then the alert pill.
    let mut rx = w - pad;
    let icon = ty.px(22.0);
    for ((_, name, _), health) in hud::LAYERS.iter().zip(&d.health).rev() {
        icons::draw(snap, &Spec::new(name, icon as u32, tint.apply(health.colour())).alpha(if *health == Health::Live { 0.95 } else { 1.0 }), rx - icon / 2.0, mid, 0.0);
        rx -= icon + ty.space(1.5);
    }
    rx -= ty.space(1.5);
    {
        let tile = ty.px(40.0);
        let (col, name) = match &d.pill.worst {
            Some(wst) => (tint.apply(wst.colour), wst.icon),
            None => (accent, "shield"),
        };
        let pw = tile + if d.pill.count > 0 { ty.px(28.0) } else { 0.0 };
        let px = rx - pw;
        let tilep = chamfer(px, mid - tile / 2.0, pw, tile, ty.chamfer_tile());
        snap.append_fill(&tilep, gsk::FillRule::Winding, &rgba(col, if d.pill.count > 0 { 0.22 } else { 0.10 }));
        snap.append_stroke(&tilep, &gsk::Stroke::new(ty.hairline() as f32), &rgba(col, 0.8));
        icons::draw(snap, &Spec::new(name, (tile * 0.55) as u32, if d.pill.count > 0 { tint.apply(theme::lighten_to_contrast(col, c(theme::BG_PANEL), 3.0)) } else { col }), px + tile / 2.0, mid, 0.0);
        if d.pill.count > 0 {
            let n = d.pill.count.to_string();
            let l = text::layout(ctx, &n, &text::CARD_TITLE, ty.px(theme::SZ_CARD_TITLE - 2.0));
            let (nw, nh) = text::size_px(&l);
            snap.save();
            snap.translate(&graphene::Point::new((px + tile + (pw - tile - nw) / 2.0) as f32, (mid - nh / 2.0) as f32));
            snap.append_layout(&l, &rgba(primary, 1.0));
            snap.restore();
        }
        rx = px - ty.space(3.0);
    }

    // The situation summary, in the space that is left (prose; truncated with an ellipsis).
    if !d.summary.is_empty() && rx - x > ty.px(120.0) {
        let l = text::layout(ctx, &d.summary, &text::PROSE, ty.px(theme::SZ_PROSE - 4.0));
        l.set_width(((rx - x) * pango::SCALE as f64) as i32);
        l.set_ellipsize(pango::EllipsizeMode::End);
        let (_, lh) = text::size_px(&l);
        snap.save();
        snap.translate(&graphene::Point::new(x as f32, (mid - lh / 2.0) as f32));
        snap.append_layout(&l, &rgba(ink(theme::TEXT_SECONDARY), 1.0));
        snap.restore();
    }

    // Bottom-left counts: icons replace the labels (planes, border crossings, cameras). Hidden while the sheet is up.
    if show_counts {
        let mut cx = pad;
        let cy = h - ty.px(ticker::BAR_PX) - ty.px(26.0);
        for (name, n) in [("plane", d.counts.0), ("landmark", d.counts.1), ("cctv", d.counts.2)] {
            let isz = ty.px(20.0);
            icons::draw(snap, &Spec::new(name, isz as u32, ink(theme::TEXT_SECONDARY)), cx + isz / 2.0, cy, 0.0);
            cx += isz + 6.0;
            cx += text_at(snap, ctx, &n.to_string(), &text::DATA, ty.px(theme::SZ_DATA - 4.0), cx, cy - ty.px(theme::SZ_DATA - 4.0) * 0.7, rgba(ink(theme::TEXT_PRIMARY), 1.0));
            cx += ty.space(2.5);
        }
    }
}
