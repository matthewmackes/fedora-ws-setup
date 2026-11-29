//! W848: artwork helpers that need no GTK. Download and cache image bytes with a size cap, and
//! compute the size to decode at. The GTK texture decode lives in the view track.

use super::cache::DiskCache;
use super::http::Http;
use std::path::PathBuf;

/// Posters are small; refuse anything bigger than this (a wrong URL must not eat memory/disk).
pub const MAX_IMAGE_BYTES: usize = 6 * 1024 * 1024;

/// True when the bytes start like a PNG, JPEG, GIF or WebP (so an HTML error page is rejected).
pub fn looks_like_image(b: &[u8]) -> bool {
    b.starts_with(&[0x89, b'P', b'N', b'G']) || b.starts_with(&[0xFF, 0xD8, 0xFF]) || b.starts_with(b"GIF8") || (b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP")
}

/// Size to decode an image at so it fits `box_w` x `box_h`, keeping aspect ratio and never
/// upscaling. Zero inputs give `(0, 0)`.
pub fn fit_size(src_w: u32, src_h: u32, box_w: u32, box_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 || box_w == 0 || box_h == 0 {
        return (0, 0);
    }
    if src_w <= box_w && src_h <= box_h {
        return (src_w, src_h);
    }
    // Scale by the tighter axis, in integer math with rounding.
    if (src_w as u64) * (box_h as u64) >= (src_h as u64) * (box_w as u64) {
        let h = ((src_h as u64 * box_w as u64 + src_w as u64 / 2) / src_w as u64).max(1) as u32;
        (box_w, h.min(box_h))
    } else {
        let w = ((src_w as u64 * box_h as u64 + src_h as u64 / 2) / src_h as u64).max(1) as u32;
        (w.min(box_w), box_h)
    }
}

pub struct ArtLoader<H: Http> {
    http: H,
    cache: DiskCache,
    max_bytes: usize,
}

impl<H: Http> ArtLoader<H> {
    pub fn new(http: H, cache: DiskCache) -> Self {
        Self { http, cache, max_bytes: MAX_IMAGE_BYTES }
    }

    pub fn with_max_bytes(mut self, n: usize) -> Self {
        self.max_bytes = n;
        self
    }

    /// Cached file path for `url`, downloading on first use. `None` on any failure (the caller
    /// shows its blurred/provider fallback). Never panics.
    pub fn fetch_path(&self, url: &str) -> Option<PathBuf> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return None;
        }
        if let Some(p) = self.cache.get_blob(url) {
            return Some(p);
        }
        let bytes = self.http.get(url, self.max_bytes).ok()?;
        if !looks_like_image(&bytes) {
            tracing::debug!("artwork {url}: not an image, dropped");
            return None;
        }
        self.cache.put_blob(url, &bytes)
    }

    pub fn fetch_bytes(&self, url: &str) -> Option<Vec<u8>> {
        std::fs::read(self.fetch_path(url)?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::*;
    use super::*;

    const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

    #[test]
    fn fit_keeps_aspect_and_never_upscales() {
        assert_eq!(fit_size(2000, 3000, 200, 300), (200, 300));
        assert_eq!(fit_size(2000, 3000, 300, 300), (200, 300));
        assert_eq!(fit_size(3000, 2000, 300, 300), (300, 200));
        assert_eq!(fit_size(100, 150, 300, 300), (100, 150), "small stays small");
        assert_eq!(fit_size(0, 10, 5, 5), (0, 0));
        assert_eq!(fit_size(10, 10, 0, 5), (0, 0));
        let (w, h) = fit_size(10_000, 1, 100, 100);
        assert_eq!((w, h), (100, 1), "extreme aspect keeps at least one pixel");
    }

    fn loader(http: FakeHttp, td: &TempDir) -> ArtLoader<FakeHttp> {
        ArtLoader::new(http, DiskCache::new(td.path().to_path_buf(), Box::new(FakeClock::new(1)), u64::MAX))
    }

    #[test]
    fn downloads_once_then_serves_from_cache_and_rejects_non_images_oversize_and_odd_schemes() {
        // Merged from `downloads_once_then_serves_from_cache` and `rejects_non_images_oversize_and_odd_schemes`; each runs in its own closure.
        (|| {
        let td = TempDir::new();
        let http = FakeHttp::default().route_bytes("p.png", PNG.to_vec());
        let l = loader(http.clone(), &td);
        let a = l.fetch_path("https://img.example/p.png").unwrap();
        let b = l.fetch_path("https://img.example/p.png").unwrap();
        assert_eq!(a, b);
        assert_eq!(http.urls().len(), 1, "second call is a cache hit");
        assert_eq!(l.fetch_bytes("https://img.example/p.png").unwrap(), PNG.to_vec());
    })();
        (|| {
        let td = TempDir::new();
        let http = FakeHttp::default().route("page", Ok("<html>nope</html>")).route_bytes("big", vec![0xFF, 0xD8, 0xFF, 1, 2, 3, 4, 5, 6, 7, 8]);
        let l = loader(http.clone(), &td).with_max_bytes(8);
        assert!(l.fetch_path("https://x/page").is_none());
        assert!(l.fetch_path("https://x/big").is_none(), "over the size cap");
        assert!(l.fetch_path("file:///etc/passwd").is_none());
        assert!(l.fetch_path("https://x/missing").is_none(), "404");
        assert_eq!(http.urls().len(), 3, "file: URL never reaches the network");
    })();
    }
}
