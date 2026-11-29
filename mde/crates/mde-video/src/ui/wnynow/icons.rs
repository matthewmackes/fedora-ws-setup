//! Lucide icons as GDK textures for the canvas. `nv::cameras::lucide` rasterises an icon (any size,
//! colour, stroke, fill); this turns the pixels into a `gdk::Texture` once per distinct request and
//! draws it, optionally turned, into a snapshot.

use gtk4 as gtk;
use gtk::{gdk, glib, graphene, prelude::*};
use nv::cameras::lucide::{self, Spec};
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    static TEXTURES: RefCell<HashMap<String, Option<gdk::Texture>>> = RefCell::new(HashMap::new());
}

/// The icon as a texture, rendered the first time and remembered. `None` for an unknown icon name.
pub fn texture(spec: &Spec) -> Option<gdk::Texture> {
    let key = format!("{spec:?}");
    TEXTURES.with(|m| {
        m.borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let r = lucide::rasterise(spec)?;
                let stride = r.px as usize * 4;
                let bytes = glib::Bytes::from_owned(r.rgba);
                Some(gdk::MemoryTexture::new(r.px as i32, r.px as i32, gdk::MemoryFormat::R8g8b8a8Premultiplied, &bytes, stride).upcast())
            })
            .clone()
    })
}

/// Draw an icon centred on (cx, cy), turned by `rotation_deg` clockwise. The icon is `spec.px` square.
pub fn draw(snap: &gtk::Snapshot, spec: &Spec, cx: f64, cy: f64, rotation_deg: f32) {
    let Some(tex) = texture(spec) else { return };
    let half = spec.px as f32 / 2.0;
    snap.save();
    snap.translate(&graphene::Point::new(cx as f32, cy as f32));
    if rotation_deg != 0.0 {
        snap.rotate(rotation_deg);
    }
    snap.append_texture(&tex, &graphene::Rect::new(-half, -half, half * 2.0, half * 2.0));
    snap.restore();
}
