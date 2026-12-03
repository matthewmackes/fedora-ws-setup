//! Weather on the map (owner's rules, 2026-12-01): each kind has its own mark, drawn as a pattern under the roads, towns, pins
//! and aircraft, with the layers' opacities budgeted (see `cameras::precip`) so no more than half of what is below is covered.
//!
//! * Radar: three intensity masks per frame (light, moderate, heavy), each filled with a repeating mark pattern of that kind
//!   (rain dashes, snow asterisks, ice cross-hatch), denser for heavier. The loop covers the last 15 minutes and glides: the
//!   two neighbouring frames are shifted along the storm's estimated drift and blended continuously.
//! * Fog: long soft horizontal wisps over the whole scope, slowly drifting.
//! * Temperature: a very faint wash, cold blue to warm amber.
//! * A small always-visible legend.

use super::rgba;
use gtk4 as gtk;
use gtk::{gdk, glib, graphene, gsk, prelude::*};
use nv::cameras::precip::{self, Precip, Sky};
use nv::cameras::radar::{self, LoopClock};
use nv::cameras::scope::Scope;
use nv::cameras::text;
use nv::cameras::theme::{self, Tint, Type};

/// The mark colour of each kind (the same on the map and the legend).
fn ink(p: Option<Precip>) -> (f64, f64, f64) {
    match p {
        Some(Precip::Rain) => (0.35, 0.71, 1.0),
        Some(Precip::Snow) => (0.92, 0.97, 1.0),
        Some(Precip::Ice) => (0.82, 0.55, 1.0),
        None => (0.79, 0.83, 0.86), // fog
    }
}

/// Spacing of the marks for the three levels, in px at 1080p: lighter is sparser.
const SPACING: [f64; 3] = [30.0, 19.0, 12.0];

/// One repeating tile of a kind at a level (`None` = fog), at `scale`.
fn make_tile(kind: Option<Precip>, level: usize, scale: f64) -> gdk::Texture {
    let (tw, th) = match kind {
        None => ((120.0 * scale).round() as i32, (44.0 * scale).round() as i32),
        _ => {
            let s = (SPACING[level] * scale).round() as i32;
            (s, s)
        }
    };
    let surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, tw, th).expect("tile surface");
    {
        let cr = gtk::cairo::Context::new(&surface).expect("tile context");
        let (r, g, b) = ink(kind);
        cr.set_source_rgba(r, g, b, 1.0);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        let (w, h) = (tw as f64, th as f64);
        let lw = scale * (1.3 + level as f64 * 0.3);
        cr.set_line_width(lw);
        match kind {
            Some(Precip::Rain) => {
                // A slanted dash.
                let len = h * 0.34;
                cr.move_to(w * 0.5 - len * 0.35, h * 0.5 - len);
                cr.line_to(w * 0.5 + len * 0.35, h * 0.5 + len);
                let _ = cr.stroke();
            }
            Some(Precip::Snow) => {
                // A little six-armed asterisk.
                let r = h * (0.13 + level as f64 * 0.03);
                for k in 0..3 {
                    let a = k as f64 * std::f64::consts::PI / 3.0;
                    cr.move_to(w * 0.5 - r * a.cos(), h * 0.5 - r * a.sin());
                    cr.line_to(w * 0.5 + r * a.cos(), h * 0.5 + r * a.sin());
                }
                let _ = cr.stroke();
            }
            Some(Precip::Ice) => {
                // A cross-hatch: both diagonals across the tile, wrapping at its edges.
                cr.set_line_width(lw * 0.85);
                for (x0, y0, x1, y1) in [(-1.0, -1.0, w + 1.0, h + 1.0), (-1.0, h + 1.0, w + 1.0, -1.0)] {
                    cr.move_to(x0, y0);
                    cr.line_to(x1, y1);
                }
                let _ = cr.stroke();
            }
            None => {
                // A long wisp, with a lighter tail.
                cr.set_line_width(scale * 1.1);
                cr.move_to(w * 0.05, h * 0.5);
                cr.curve_to(w * 0.3, h * 0.35, w * 0.55, h * 0.65, w * 0.95, h * 0.5);
                let _ = cr.stroke();
            }
        }
    }
    let _ = surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.take_data().expect("tile data").to_vec();
    let bytes = glib::Bytes::from_owned(data);
    gdk::MemoryTexture::new(tw, th, gdk::MemoryFormat::B8g8r8a8Premultiplied, &bytes, stride).upcast()
}

/// The pattern tiles for the output's scale, built once.
pub struct Tiles {
    scale_q: u32,
    precip: Vec<gdk::Texture>, // [kind * 3 + level]
    fog: gdk::Texture,
}

impl Tiles {
    pub fn new(scale: f64) -> Tiles {
        let mut v = Vec::new();
        for k in [Precip::Rain, Precip::Snow, Precip::Ice] {
            for level in 0..3 {
                v.push(make_tile(Some(k), level, scale));
            }
        }
        Tiles { scale_q: (scale * 100.0) as u32, precip: v, fog: make_tile(None, 0, scale) }
    }

    pub fn for_scale(cur: Option<Tiles>, scale: f64) -> Tiles {
        match cur {
            Some(t) if t.scale_q == (scale * 100.0) as u32 => t,
            _ => Tiles::new(scale),
        }
    }

    fn tile(&self, kind: Precip, level: usize) -> &gdk::Texture {
        let k = match kind {
            Precip::Rain => 0,
            Precip::Snow => 1,
            Precip::Ice => 2,
        };
        &self.precip[k * 3 + level]
    }
}

/// The decoded radar loop: per frame, three level masks, plus the estimated drift between each frame and the next.
pub struct RadarLayer {
    masks: Vec<[gdk::Texture; 3]>,
    /// Drift from frame i to frame i+1, in frame pixels.
    shifts: Vec<(f64, f64)>,
    frame_px: (f64, f64),
    pub bbox: (f64, f64, f64, f64),
    clock: LoopClock,
}

impl RadarLayer {
    pub fn new(frames: &[radar::Frame], bbox: (f64, f64, f64, f64)) -> Option<Self> {
        let good: Vec<&radar::Frame> = precip::recent(frames).iter().filter(|f| f.w > 0 && f.h > 0 && f.rgba.len() == (f.w * f.h * 4) as usize).collect();
        let first = good.first()?;
        let masks = good
            .iter()
            .map(|f| {
                let one = |level| {
                    let bytes = glib::Bytes::from_owned(precip::level_mask(&f.rgba, level));
                    gdk::MemoryTexture::new(f.w as i32, f.h as i32, gdk::MemoryFormat::R8g8b8a8Premultiplied, &bytes, f.w as usize * 4).upcast::<gdk::Texture>()
                };
                [one(0), one(1), one(2)]
            })
            .collect::<Vec<_>>();
        let shifts = good.windows(2).map(|w| precip::shift_between(w[0], w[1])).collect();
        let n = masks.len();
        // A slow glide: each step takes 1.6 s and is all blend; the latest frame is held a moment, then the loop restarts.
        let clock = LoopClock { frames: n, step_ms: 1600, hold_ms: 2400, fade_ms: 1600 };
        Some(RadarLayer { masks, shifts, frame_px: (first.w as f64, first.h as f64), bbox, clock })
    }

    pub fn frames(&self) -> usize {
        self.masks.len()
    }

    /// Draw the weather marks for the current moment of the loop. `now_ms` far in the future (frozen) lands on the latest frame.
    /// `sweep_deg` (clockwise from north, about the scope's centre) lights the weather the radar sweep has just passed.
    pub fn draw(&self, snap: &gtk::Snapshot, scope: &Scope, now_ms: u64, sky: Sky, tiles: &Tiles, sweep_deg: Option<f64>) {
        let (x, y, w, h) = radar::bbox_rect(scope, self.bbox);
        let rect = graphene::Rect::new(x as f32, y as f32, w as f32, h as f32);
        snap.push_clip(&rect);
        self.marks(snap, scope, now_ms, sky, tiles, precip::RADAR_MARK_MAX);
        if let Some(deg) = sweep_deg {
            // The sweep's wake: the same marks again, only where the sweep has been in the last SWEEP_TRAIL_DEG degrees, strongest
            // right behind the line and fading away behind it.
            let (cx, cy) = scope.centre();
            let trail = 1.0 - precip::SWEEP_TRAIL_DEG / 360.0;
            let clear = gdk::RGBA::new(0.0, 0.0, 0.0, 0.0);
            let solid = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
            let stops = [gsk::ColorStop::new(0.0, clear), gsk::ColorStop::new(trail as f32, clear), gsk::ColorStop::new(1.0, solid)];
            snap.push_mask(gsk::MaskMode::Alpha);
            snap.append_conic_gradient(&graphene::Rect::new(0.0, 0.0, scope.w as f32, scope.h as f32), &graphene::Point::new(cx as f32, cy as f32), deg as f32, &stops);
            snap.pop();
            self.marks(snap, scope, now_ms, sky, tiles, precip::sweep_top_opacity());
            snap.pop();
        }
        snap.pop();
    }

    fn marks(&self, snap: &gtk::Snapshot, scope: &Scope, now_ms: u64, sky: Sky, tiles: &Tiles, opacity: f64) {
        let pos = self.clock.at(now_ms);
        let (x, y, w, h) = radar::bbox_rect(scope, self.bbox);
        let rect = graphene::Rect::new(x as f32, y as f32, w as f32, h as f32);
        let k = (w / self.frame_px.0, h / self.frame_px.1);
        let (sx, sy) = if pos.from != pos.to { self.shifts.get(pos.from).copied().unwrap_or((0.0, 0.0)) } else { (0.0, 0.0) };
        let t = pos.blend;
        snap.push_opacity(opacity);
        for level in 0..3 {
            snap.push_mask(gsk::MaskMode::Alpha);
            // The mask: where this level is, the frame before shifted ahead and the frame after shifted back, blended.
            if pos.from == pos.to || t <= 0.0 {
                snap.append_scaled_texture(&self.masks[pos.from][level], gsk::ScalingFilter::Linear, &rect);
            } else {
                for (idx, off, alpha) in [(pos.from, (sx * t, sy * t), 1.0 - t), (pos.to, (-sx * (1.0 - t), -sy * (1.0 - t)), t)] {
                    snap.save();
                    snap.translate(&graphene::Point::new((off.0 * k.0) as f32, (off.1 * k.1) as f32));
                    snap.push_opacity(alpha);
                    snap.append_scaled_texture(&self.masks[idx][level], gsk::ScalingFilter::Linear, &rect);
                    snap.pop();
                    snap.restore();
                }
            }
            snap.pop();
            // The source: the kind's marks at this level, repeating over the whole picture.
            let tile = tiles.tile(sky.precip, level);
            let tr = graphene::Rect::new(x as f32, y as f32, tile.width() as f32, tile.height() as f32);
            snap.push_repeat(&rect, Some(&tr));
            snap.append_texture(tile, &tr);
            snap.pop();
            snap.pop();
        }
        snap.pop();
    }
}

/// Fog: wisps across the whole window, drifting slowly sideways; denser fog is more of them, never more than `FOG_MAX` opaque.
pub fn draw_fog(snap: &gtk::Snapshot, w: f64, h: f64, fog: f64, now_ms: u64, tiles: &Tiles) {
    if fog <= 0.02 {
        return;
    }
    let rect = graphene::Rect::new(0.0, 0.0, w as f32, h as f32);
    let tile = &tiles.fog;
    let drift = (now_ms as f64 / 1000.0 * 6.0) % tile.width() as f64;
    let tr = graphene::Rect::new(drift as f32 - tile.width() as f32, 0.0, tile.width() as f32, tile.height() as f32);
    snap.push_opacity(precip::FOG_MAX * fog.clamp(0.0, 1.0));
    snap.push_repeat(&rect, Some(&tr));
    snap.append_texture(tile, &tr);
    snap.pop();
    snap.pop();
}

/// The faint temperature wash.
pub fn draw_tint(snap: &gtk::Snapshot, w: f64, h: f64, temp_f: Option<f64>) {
    let Some(f) = temp_f else { return };
    let ((r, g, b), a) = precip::tint_for(f);
    snap.append_color(&gdk::RGBA::new(r as f32, g as f32, b as f32, a as f32), &graphene::Rect::new(0.0, 0.0, w as f32, h as f32));
}

/// The small always-visible key, bottom left above the ticker: the four marks, the kind the map is showing now, and how
/// density reads. Text in the console's own type.
pub fn draw_legend(snap: &gtk::Snapshot, ctx: &gtk::pango::Context, w: f64, h: f64, ty: Type, tint: Tint, sky: Sky, tiles: &Tiles) {
    let _ = w;
    let pad = ty.px(8.0);
    let sw = ty.px(40.0);
    let row = ty.px(20.0);
    let size = ty.px(theme::SZ_LABEL - 6.0).max(10.0);
    let rows = 6.0; // title, four kinds, density
    let (bw, bh) = (ty.px(176.0), pad * 2.0 + row * rows);
    let (x, y) = (ty.px(16.0), h - ticker_clearance(ty) - bh - ty.px(40.0));
    let bg = tint.apply(theme::c(theme::BG_PANEL));
    snap.append_color(&rgba(bg, 0.72), &graphene::Rect::new(x as f32, y as f32, bw as f32, bh as f32));
    let label = |snap: &gtk::Snapshot, s: &str, lx: f64, ly: f64, a: f64, bright: bool| {
        let l = text::layout(ctx, s, &text::MAP, size);
        let (_, lh) = text::size_px(&l);
        snap.save();
        snap.translate(&graphene::Point::new(lx as f32, (ly + (row - lh) / 2.0) as f32));
        let col = tint.apply(theme::c(if bright { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY }));
        snap.append_layout(&l, &rgba(col, a));
        snap.restore();
    };
    label(snap, "WEATHER", x + pad, y + pad, 0.9, false);
    let kinds = [(Some(Precip::Rain), "Rain"), (Some(Precip::Snow), "Snow"), (Some(Precip::Ice), "Ice"), (None, "Fog")];
    for (i, (k, name)) in kinds.iter().enumerate() {
        let ry = y + pad + row * (i as f64 + 1.0);
        let on = match k {
            Some(p) => *p == sky.precip,
            None => sky.fog > 0.02,
        };
        let sr = graphene::Rect::new((x + pad) as f32, (ry + 2.0) as f32, sw as f32, (row - 4.0) as f32);
        snap.push_clip(&sr);
        snap.push_opacity(if on { 1.0 } else { 0.45 });
        let tile = match k {
            Some(p) => tiles.tile(*p, 1),
            None => &tiles.fog,
        };
        let tr = graphene::Rect::new(sr.x(), sr.y(), tile.width() as f32, tile.height() as f32);
        snap.push_repeat(&sr, Some(&tr));
        snap.append_texture(tile, &tr);
        snap.pop();
        snap.pop();
        snap.pop();
        label(snap, name, x + pad + sw + pad, ry, if on { 1.0 } else { 0.6 }, on);
    }
    // Density: light, moderate and heavy swatches of the kind on show.
    let ry = y + pad + row * 5.0;
    let small = (sw - pad) / 3.0;
    for level in 0..3 {
        let sr = graphene::Rect::new((x + pad + small * level as f64) as f32, (ry + 2.0) as f32, (small - 2.0) as f32, (row - 4.0) as f32);
        let tile = tiles.tile(sky.precip, level);
        let tr = graphene::Rect::new(sr.x(), sr.y(), tile.width() as f32, tile.height() as f32);
        snap.push_clip(&sr);
        snap.push_repeat(&sr, Some(&tr));
        snap.append_texture(tile, &tr);
        snap.pop();
        snap.pop();
    }
    label(snap, "light → heavy", x + pad + sw + pad, ry, 0.8, false);
}

fn ticker_clearance(ty: Type) -> f64 {
    super::ticker::BAR_PX * ty.scale
}
