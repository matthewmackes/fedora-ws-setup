//! Draws the alert takeover band (W987, spec 6.6): a full-width band that wipes down under the HUD in the alert's
//! hazard colour, its icon pulsing, with the event and area on it in black or white (whichever reads better on
//! that fill). The affected area's flash is drawn by the canvas through the alert layer's opacity.

use super::{icons, rgba};
use gtk4 as gtk;
use gtk::{graphene, gsk, pango, prelude::*};
use nv::cameras::alerts::View;
use nv::cameras::lucide::Spec;
use nv::cameras::text;
use nv::cameras::theme::{self, Tint, Type};

/// The band's height at 1080p.
pub const BAND_PX: f64 = 64.0;
/// The HUD bar it sits under, at 1080p.
const HUD_PX: f64 = 64.0;

pub fn draw(snap: &gtk::Snapshot, ctx: &pango::Context, view: &View, w: f64, ty: Type, tint: Tint) {
    if view.band <= 0.001 {
        return;
    }
    let fill = tint.apply(theme::alert_colour(&view.banner.event, view.banner.severity));
    let ink = theme::text_on(fill);
    let (top, full) = (ty.px(HUD_PX), ty.px(BAND_PX));
    // Wipe down: the band is revealed from its top edge to its bottom.
    snap.push_clip(&graphene::Rect::new(0.0, top as f32, w as f32, (full * view.band) as f32));
    snap.append_color(&rgba(fill, 1.0), &graphene::Rect::new(0.0, top as f32, w as f32, full as f32));
    // A hairline at the bottom edge.
    let edge = gsk::PathBuilder::new();
    edge.move_to(0.0, (top + full) as f32);
    edge.line_to(w as f32, (top + full) as f32);
    snap.append_stroke(&edge.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(ink, 0.35));

    // The hazard icon pulses once a second.
    let pulse = 1.0 + 0.12 * (0.5 - 0.5 * (std::f64::consts::TAU * view.age).cos());
    let isz = ty.px(40.0) * pulse;
    let (ix, iy) = (ty.space(3.0) + ty.px(20.0), top + full / 2.0);
    icons::draw(snap, &Spec::new(nv::cameras::hud::hazard_icon(&view.banner.event), isz as u32, ink), ix, iy, 0.0);

    let x = ix + ty.px(20.0) + ty.space(2.0);
    let title = text::layout(ctx, &view.banner.event, &text::CARD_TITLE, ty.px(theme::SZ_CARD_TITLE));
    let (tw, th) = text::size_px(&title);
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, (iy - th / 2.0) as f32));
    snap.append_layout(&title, &rgba(ink, 1.0));
    snap.restore();
    if !view.banner.area.is_empty() {
        let area = text::layout(ctx, &view.banner.area, &text::PROSE, ty.px(theme::SZ_PROSE));
        area.set_width(((w - x - tw - ty.space(8.0)) * pango::SCALE as f64) as i32);
        area.set_ellipsize(pango::EllipsizeMode::End);
        let (_, ah) = text::size_px(&area);
        snap.save();
        snap.translate(&graphene::Point::new((x + tw + ty.space(3.0)) as f32, (iy - ah / 2.0) as f32));
        snap.append_layout(&area, &rgba(ink, 0.92));
        snap.restore();
    }
    snap.pop();
}
