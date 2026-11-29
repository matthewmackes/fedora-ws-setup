//! Artwork textures for the GTK views (W848): decode and downscale OFF the UI thread to the size
//! it will be drawn at, keep the total texture memory under a ceiling, and fall back to a blurred
//! stand-in when there is no art. The network and disk half is [`crate::meta::art`].

use gtk4 as gtk;
use gtk::prelude::*;
use std::collections::VecDeque;
use std::sync::mpsc;

/// A decoded, already-downscaled image as RGBA8. Plain bytes, so it can cross threads.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Decoded {
    pub fn bytes(&self) -> usize {
        self.rgba.len()
    }
}

/// Decode `bytes` and shrink to fit the box (never enlarge). Runs on a worker thread.
pub fn decode_scaled(bytes: &[u8], box_w: u32, box_h: u32) -> Option<Decoded> {
    let img = image::load_from_memory(bytes).ok()?;
    let (w, h) = crate::meta::art::fit_size(img.width(), img.height(), box_w, box_h);
    let img = if (w, h) != (img.width(), img.height()) { img.resize_exact(w.max(1), h.max(1), image::imageops::FilterType::Triangle) } else { img };
    let rgba = img.to_rgba8();
    Some(Decoded { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
}

/// A tiny, heavily blurred, dark stand-in drawn when a programme has no art: 8×12 px of the average
/// colour of the title's hash, stretched by GTK. Deterministic, so a tile does not flicker.
pub fn placeholder(seed: &str) -> Decoded {
    let mut h: u32 = 2166136261;
    for b in seed.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    let (r, g, b) = (30 + (h & 0x3f) as u8, 30 + ((h >> 8) & 0x3f) as u8, 36 + ((h >> 16) & 0x3f) as u8);
    let (w, hgt) = (8u32, 12u32);
    let mut rgba = Vec::with_capacity((w * hgt * 4) as usize);
    for y in 0..hgt {
        // A soft vertical falloff so it reads as a gradient once scaled up.
        let k = 1.0 - 0.45 * (y as f32 / hgt as f32);
        for _ in 0..w {
            rgba.extend_from_slice(&[(r as f32 * k) as u8, (g as f32 * k) as u8, (b as f32 * k) as u8, 255]);
        }
    }
    Decoded { width: w, height: hgt, rgba }
}

/// Keeps the total decoded size under a ceiling by evicting the least recently used keys.
#[derive(Debug)]
pub struct Budget {
    max_bytes: usize,
    used: usize,
    order: VecDeque<(String, usize)>,
}

impl Budget {
    pub fn new(max_bytes: usize) -> Self {
        Self { max_bytes, used: 0, order: VecDeque::new() }
    }

    pub fn used(&self) -> usize {
        self.used
    }

    /// Record a key as just used with this size; returns the keys that must now be dropped.
    pub fn touch(&mut self, key: &str, bytes: usize) -> Vec<String> {
        if let Some(i) = self.order.iter().position(|(k, _)| k == key) {
            let (_, old) = self.order.remove(i).unwrap();
            self.used -= old;
        }
        self.order.push_back((key.to_string(), bytes));
        self.used += bytes;
        let mut evicted = Vec::new();
        while self.used > self.max_bytes && self.order.len() > 1 {
            let (k, b) = self.order.pop_front().unwrap();
            self.used -= b;
            evicted.push(k);
        }
        evicted
    }
}

/// Texture cache + off-thread decoding. Call [`ArtCache::request`] from the UI thread and
/// [`ArtCache::pump`] from a timer; finished images arrive through the callback.
pub struct ArtCache {
    budget: Budget,
    textures: std::collections::HashMap<String, gtk::gdk::Texture>,
    tx: mpsc::Sender<(String, Option<Decoded>)>,
    rx: mpsc::Receiver<(String, Option<Decoded>)>,
    pending: std::collections::HashSet<String>,
}

impl ArtCache {
    pub fn new(max_bytes: usize) -> Self {
        let (tx, rx) = mpsc::channel();
        Self { budget: Budget::new(max_bytes), textures: Default::default(), tx, rx, pending: Default::default() }
    }

    pub fn get(&mut self, key: &str) -> Option<gtk::gdk::Texture> {
        let t = self.textures.get(key).cloned()?;
        // Reading counts as use.
        let bytes = (t.width() * t.height() * 4) as usize;
        for k in self.budget.touch(key, bytes) {
            self.textures.remove(&k);
        }
        Some(t)
    }

    /// Decode `bytes` for `key` on a worker thread, scaled to the box. A key already pending or
    /// cached is not started again.
    pub fn request(&mut self, key: &str, bytes: Vec<u8>, box_w: u32, box_h: u32) {
        if self.textures.contains_key(key) || !self.pending.insert(key.to_string()) {
            return;
        }
        let (tx, key) = (self.tx.clone(), key.to_string());
        std::thread::spawn(move || {
            let _ = tx.send((key, decode_scaled(&bytes, box_w, box_h)));
        });
    }

    /// Collect finished decodes (UI thread). Returns the keys whose textures are now available.
    pub fn pump(&mut self) -> Vec<String> {
        let mut ready = Vec::new();
        while let Ok((key, dec)) = self.rx.try_recv() {
            self.pending.remove(&key);
            let Some(d) = dec else { continue };
            let tex = gtk::gdk::MemoryTexture::new(d.width as i32, d.height as i32, gtk::gdk::MemoryFormat::R8g8b8a8, &gtk::glib::Bytes::from_owned(d.rgba.clone()), (d.width * 4) as usize);
            for k in self.budget.touch(&key, d.bytes()) {
                self.textures.remove(&k);
            }
            self.textures.insert(key.clone(), tex.upcast());
            ready.push(key);
        }
        ready
    }

    pub fn used_bytes(&self) -> usize {
        self.budget.used()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 40, 40, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn big_images_shrink_to_the_box_and_keep_their_shape__and_garbage_does_not_decode_and_the_placeholder_is_det() {
        // Merged from `big_images_shrink_to_the_box_and_keep_their_shape_and_small_images_are_never_enlarged` and `garbage_does_not_decode_and_the_placeholder_is_deterministic_and_dark`; each runs in its own closure.
        (|| {
        // Merged from `big_images_shrink_to_the_box_and_keep_their_shape` and `small_images_are_never_enlarged`; each runs in its own closure.
        (|| {
        let d = decode_scaled(&png(2000, 3000), 220, 330).unwrap();
        assert_eq!((d.width, d.height), (220, 330));
        assert_eq!(d.rgba.len(), 220 * 330 * 4);
    })();
        (|| {
        let d = decode_scaled(&png(100, 150), 220, 330).unwrap();
        assert_eq!((d.width, d.height), (100, 150));
    })();
    })();
        (|| {
        // Merged from `garbage_does_not_decode` and `the_placeholder_is_deterministic_and_dark`; each runs in its own closure.
        (|| {
        assert!(decode_scaled(b"not an image", 220, 330).is_none());
    })();
        (|| {
        let a = placeholder("Columbo");
        assert_eq!(a, placeholder("Columbo"));
        assert_ne!(a, placeholder("Cheers"));
        assert!(a.rgba.chunks(4).all(|p| p[0] < 120 && p[1] < 120 && p[2] < 120 && p[3] == 255));
    })();
    })();
    }

    #[test]
    fn the_budget_evicts_least_recently_used_first_and_on_and_decoding_happens_off_the_ui_thread_and_arrives_as_() {
        // Merged from `the_budget_evicts_least_recently_used_first_and_one_oversize_item_is_kept_not_looped_forever` and `decoding_happens_off_the_ui_thread_and_arrives_as_a_texture`; each runs in its own closure.
        (|| {
        // Merged from `the_budget_evicts_least_recently_used_first` and `one_oversize_item_is_kept_not_looped_forever`; each runs in its own closure.
        (|| {
        let mut b = Budget::new(1000);
        assert!(b.touch("a", 400).is_empty());
        assert!(b.touch("b", 400).is_empty());
        assert!(b.touch("a", 400).is_empty(), "touching a makes b the oldest");
        assert_eq!(b.touch("c", 400), vec!["b".to_string()]);
        assert!(b.used() <= 1000);
    })();
        (|| {
        let mut b = Budget::new(100);
        assert!(b.touch("huge", 5000).is_empty(), "the only item is never evicted");
        assert_eq!(b.touch("next", 50), vec!["huge".to_string()]);
    })();
    })();
        (|| {
        let _ = crate::view::on_gtk(|| {
            let mut c = ArtCache::new(50 * 1024 * 1024);
            c.request("poster", png(1000, 1500), 220, 330);
            c.request("poster", png(1000, 1500), 220, 330); // not started twice
            let mut ready = Vec::new();
            for _ in 0..200 {
                ready = c.pump();
                if !ready.is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(ready, vec!["poster".to_string()]);
            let t = c.get("poster").expect("texture cached");
            assert_eq!((t.width(), t.height()), (220, 330));
            assert_eq!(c.used_bytes(), 220 * 330 * 4);
        });
    })();
    }
}
