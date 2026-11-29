//! The WNY Now ticker (W979): the news and alert chyron, ported from the old cairo bar onto GSK. An opaque
//! bar along the bottom edge: the logo of the source whose headline is at the left (a text badge when the
//! publisher's feed has no logo), then the headlines scrolling in a lane that slides out beneath it. Alerts
//! are chamfered tags in their NWS hazard colour with the hazard's icon; headlines are plain text; a small
//! dim diamond sits in each gap; the scroll is slower and the text dimmer when nothing is urgent (calm mode).
//!
//! The model (`nv::cameras::chyron::Ticker`) is unchanged: it lays text out by a fixed character width, which
//! is exact here because JetBrains Mono's advance is 0.6 em.

use super::{icons, rgba};
use gtk4 as gtk;
use gtk::{gdk, glib, graphene, gsk, pango, prelude::*};
use nv::cameras::chyron::{self, Item, Ticker};
use nv::cameras::hud;
use nv::cameras::logo;
use nv::cameras::lucide::Spec;
use nv::cameras::text;
use nv::cameras::theme::{self, c, Tint, Type};
use nv::cameras::weather::Severity;
use std::collections::HashMap;

/// Base speed in px/s at 1080p (about 70 at the old 18 px text; the text is larger now).
pub const SPEED_PX_S: f64 = 90.0;
/// Pixels of bar height at 1080p.
pub const BAR_PX: f64 = 48.0;
/// The bug (logo) width at 1080p.
pub const BUG_PX: f64 = 190.0;
/// A key press pauses the scroll this long.
pub const PAUSE_MS: u64 = 4000;

pub struct TickerView {
    pub ticker: Ticker,
    /// A source's logo, decoded from its own feed, as a straight-alpha texture with its pixel size.
    logos: HashMap<String, (gdk::Texture, u32, u32)>,
    /// When a key-press pause ends (ms on the frame clock).
    resume_at: Option<u64>,
    /// The size the ticker was laid out for: a change in output size re-measures the glyph width.
    laid_for: f64,
}

impl Default for TickerView {
    fn default() -> Self {
        TickerView { ticker: Ticker::new(SPEED_PX_S, 0.6 * 26.0), logos: HashMap::new(), resume_at: None, laid_for: 0.0 }
    }
}

impl TickerView {
    pub fn set_items(&mut self, items: Vec<Item>) {
        self.ticker.set_items(items);
    }

    /// Register a publisher's logo from decoded RGBA pixels.
    pub fn set_logo(&mut self, source: &str, w: u32, h: u32, rgba_px: Vec<u8>) {
        if w == 0 || h == 0 || rgba_px.len() != (w * h * 4) as usize {
            return;
        }
        let bytes = glib::Bytes::from_owned(rgba_px);
        let tex: gdk::Texture = gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, w as usize * 4).upcast();
        self.logos.insert(source.to_string(), (tex, w, h));
    }

    /// Pause for a moment (a key was pressed: the reader is using the map).
    pub fn pause(&mut self, now_ms: u64) {
        self.ticker.set_paused(true);
        self.resume_at = Some(now_ms + PAUSE_MS);
    }

    /// Advance the scroll by `dt` seconds of frame-clock time; ends a pause when its time is up. The size
    /// (`ty`) sets the speed and the character width the model lays text out with.
    pub fn tick(&mut self, ctx: &pango::Context, ty: Type, dt: f64, now_ms: u64) {
        if (self.laid_for - ty.scale).abs() > 1e-9 {
            let size = ty.px(theme::SZ_TICKER);
            self.ticker.char_px = text::measure(ctx, "0", &text::TICKER, size).max(1.0);
            self.ticker.speed = SPEED_PX_S * ty.scale;
            self.laid_for = ty.scale;
        }
        if self.resume_at.is_some_and(|t| now_ms >= t) {
            self.ticker.set_paused(false);
            self.resume_at = None;
        }
        self.ticker.advance(dt);
    }

    /// The story at the left of the bar, if it has a web address (only http(s) is ever opened).
    pub fn current_story_url(&self, width: f64, ty: Type) -> Option<String> {
        let lane = (width - ty.px(BUG_PX)).max(0.0);
        chyron::story_url(&self.ticker.current(lane)?)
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

/// The event name at the start of an alert line ("SMALL CRAFT ADVISORY: Conneaut OH to Ripley NY").
fn event_of(line: &str) -> &str {
    line.split(':').next().unwrap_or(line).trim()
}

/// Draw the bar. `size` is the window; the bar sits along the bottom.
pub fn draw(snap: &gtk::Snapshot, ctx: &pango::Context, v: &TickerView, w: f64, h: f64, ty: Type, tint: Tint) {
    let bar = ty.px(BAR_PX);
    let y0 = h - bar;
    let ink = |hex: u32| tint.apply(c(hex));
    let accent = ink(theme::ACCENT);
    snap.append_color(&rgba(ink(theme::BG_PANEL), 1.0), &graphene::Rect::new(0.0, y0 as f32, w as f32, bar as f32));
    let line = gsk::PathBuilder::new();
    line.move_to(0.0, y0 as f32);
    line.line_to(w as f32, y0 as f32);
    snap.append_stroke(&line.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, theme::LINE_HAIR_ALPHA));

    let size = ty.px(theme::SZ_TICKER);
    let mid = y0 + bar / 2.0;
    let text_y = |layout: &pango::Layout| mid - text::size_px(layout).1 / 2.0;
    let bug = ty.px(BUG_PX);
    let lane = (w - bug).max(0.0);

    if v.ticker.items().is_empty() {
        let l = text::layout(ctx, "Loading news and alerts…", &text::TICKER, size);
        snap.save();
        snap.translate(&graphene::Point::new(ty.space(2.0) as f32, text_y(&l) as f32));
        snap.append_layout(&l, &rgba(ink(theme::TEXT_SECONDARY), 0.7));
        snap.restore();
        return;
    }

    // The scrolling lane, clipped so headlines slide out beneath the bug.
    snap.push_clip(&graphene::Rect::new(bug as f32, y0 as f32, lane as f32, bar as f32));
    let calm = v.ticker.is_calm();
    let gap = v.ticker.char_px * chyron::SEPARATOR.chars().count() as f64;
    for p in v.ticker.layout(lane) {
        let x = bug + p.x;
        let tw = p.text.chars().count() as f64 * v.ticker.char_px;
        // A small dim diamond in the middle of the gap before each item.
        {
            let (dx, dy, r) = (x - gap / 2.0, mid, 4.0 * ty.scale);
            let d = gsk::PathBuilder::new();
            d.move_to(dx as f32, (dy - r) as f32);
            d.line_to((dx + r) as f32, dy as f32);
            d.line_to(dx as f32, (dy + r) as f32);
            d.line_to((dx - r) as f32, dy as f32);
            d.close();
            snap.append_fill(&d.to_path(), gsk::FillRule::Winding, &rgba(ink(theme::TEXT_DIM), 0.8));
        }
        let l = text::layout(ctx, &p.text, &text::TICKER, size);
        match p.alert {
            Some(sev) => {
                // An alert is a tag in its NWS hazard colour: the hazard's icon, then the text in black or white.
                let event = event_of(&p.text);
                let fill = tint.apply(theme::alert_colour(event, sev));
                let icon = ty.px(24.0);
                let pad = ty.space(1.0);
                let tag_w = pad + icon + pad * 0.6 + tw + pad;
                let tag = chamfer(x - pad, y0 + ty.space(0.6), tag_w, bar - ty.space(1.2), ty.chamfer_tile());
                snap.append_fill(&tag, gsk::FillRule::Winding, &rgba(fill, 1.0));
                let on = theme::text_on(fill);
                icons::draw(snap, &Spec::new(hud::hazard_icon(event), icon as u32, on), x - pad + pad + icon / 2.0, mid, 0.0);
                snap.save();
                snap.translate(&graphene::Point::new((x + icon + pad * 0.6) as f32, text_y(&l) as f32));
                snap.append_layout(&l, &rgba(on, 1.0));
                snap.restore();
                let _ = sev == Severity::Extreme;
            }
            None => {
                snap.save();
                snap.translate(&graphene::Point::new(x as f32, text_y(&l) as f32));
                snap.append_layout(&l, &rgba(ink(if calm { theme::TEXT_SECONDARY } else { theme::TEXT_PRIMARY }), if calm { 0.8 } else { 1.0 }));
                snap.restore();
            }
        }
    }
    snap.pop();

    // The bug: the logo of the source whose headline is at the left, or a text badge when it has none.
    snap.append_color(&rgba(ink(theme::BG_PANEL), 1.0), &graphene::Rect::new(0.0, y0 as f32, bug as f32, bar as f32));
    if let Some(cur) = v.ticker.current(lane) {
        let (pad_x, pad_y) = (ty.space(1.0), ty.space(0.8));
        let (bw, bh) = (bug - pad_x * 2.0, bar - pad_y * 2.0);
        match v.logos.get(&cur.source) {
            Some((tex, iw, ih)) => {
                let (lw, lh) = logo::fit_logo(*iw, *ih, bh, bw);
                let (lx, ly) = (pad_x + (bw - lw) / 2.0, y0 + pad_y + (bh - lh) / 2.0);
                snap.append_scaled_texture(tex, gsk::ScalingFilter::Linear, &graphene::Rect::new(lx as f32, ly as f32, lw as f32, lh as f32));
            }
            None => {
                let text_badge = logo::badge_text(&cur.source);
                let (r, g, b) = logo::badge_rgb(&cur.source);
                let fill = tint.apply(theme::Rgb::new(r, g, b));
                snap.append_fill(&chamfer(pad_x, y0 + pad_y, bw, bh, ty.chamfer_tile()), gsk::FillRule::Winding, &rgba(fill, 1.0));
                let l = text::layout(ctx, &text_badge, &text::LABEL, ty.px(theme::SZ_LABEL - 2.0));
                let (tw, th) = text::size_px(&l);
                snap.save();
                snap.translate(&graphene::Point::new((pad_x + (bw - tw) / 2.0) as f32, (y0 + pad_y + (bh - th) / 2.0) as f32));
                snap.append_layout(&l, &rgba(theme::text_on(fill), 1.0));
                snap.restore();
            }
        }
        // A thin edge where the text slides out.
        let e = gsk::PathBuilder::new();
        e.move_to(bug as f32, (y0 + ty.space(0.8)) as f32);
        e.line_to(bug as f32, (h - ty.space(0.8)) as f32);
        snap.append_stroke(&e.to_path(), &gsk::Stroke::new(ty.hairline() as f32), &rgba(accent, 0.35));
    }
}
