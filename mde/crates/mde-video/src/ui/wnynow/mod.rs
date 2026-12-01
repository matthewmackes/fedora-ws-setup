//! WNY Now view code (the redesigned Cameras screen). Headless models and numbers live in
//! `nv::cameras::*`; this module only draws them. Spec: `mde-video/EPIC-WNY-NOW.md`.

pub mod camview;
pub mod canvas;
pub mod cards;
pub mod chime;
pub mod hud;
pub mod icons;
pub mod keycard;
pub mod live;
pub mod model3d;
pub mod sheet;
pub mod takeover;
pub mod ticker;
pub mod weatherlayer;

use gtk4 as gtk;
use gtk::gdk;
use nv::cameras::theme::{self, Tint, Type};

/// Install the generated stylesheet (fonts, panels, HUD classes) for the display. Returns the
/// provider so a later call can replace it when the output size or the day/night tint changes.
pub fn install_css(display: &gdk::Display, height: i32, tint: Tint) -> gtk::CssProvider {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&theme::css(Type::for_output(height), tint));
    gtk::style_context_add_provider_for_display(display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 10);
    provider
}

/// Convert a theme colour to GDK's, with an opacity.
pub fn rgba(c: theme::Rgb, alpha: f64) -> gdk::RGBA {
    gdk::RGBA::new(c.r as f32, c.g as f32, c.b as f32, alpha as f32)
}
