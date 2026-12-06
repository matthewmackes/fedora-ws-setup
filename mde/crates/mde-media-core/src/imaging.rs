//! Image helpers shared by the Neighbourhood media apps: accent colour from
//! artwork, stable cache keys, and an on-disk image cache with fetch.

use anyhow::{bail, Result};
use md5::Digest;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

/// URL, and the old 120-character filename cut off `id=`, so every album
/// collided or missed the cache.
pub fn stable_art_key(url: &str) -> String {
    let Ok(parsed) = url::Url::parse(url) else {
        return url.to_string();
    };
    let host = parsed.host_str().unwrap_or("");
    let path = parsed.path();
    if let Some((_, id)) = parsed.query_pairs().find(|(k, _)| k == "id") {
        return format!("{host}{path}?id={id}");
    }
    format!("{host}{path}")
}

pub fn looks_like_image(bytes: &[u8]) -> bool {
    bytes.len() >= 32
        && (bytes.starts_with(b"\xFF\xD8")
            || bytes.starts_with(b"\x89PNG")
            || bytes.starts_with(b"GIF8")
            || (bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP"))
}

/// Average the colorful pixels, then keep the result visible on the dark shell.
pub fn accent_from_samples(pixels: &[(u8, u8, u8)]) -> (u8, u8, u8) {
    if pixels.is_empty() {
        return (90, 150, 200);
    }
    let mut count = 0u64;
    let mut r = 0u64;
    let mut g = 0u64;
    let mut b = 0u64;
    for &(pr, pg, pb) in pixels {
        let max = pr.max(pg).max(pb);
        let min = pr.min(pg).min(pb);
        if max < 28 || min > 232 {
            continue;
        }
        r += pr as u64;
        g += pg as u64;
        b += pb as u64;
        count += 1;
    }
    if count == 0 {
        for &(pr, pg, pb) in pixels {
            r += pr as u64;
            g += pg as u64;
            b += pb as u64;
        }
        count = pixels.len() as u64;
    }
    lift_accent(
        (r / count) as u8,
        (g / count) as u8,
        (b / count) as u8,
    )
}

fn lift_accent(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let lum = relative_luminance(r, g, b);
    if lum < 0.08 {
        mix(r, g, b, 70, 120, 170, 0.55)
    } else if lum > 0.85 {
        mix(r, g, b, 40, 70, 110, 0.45)
    } else {
        (r, g, b)
    }
}

fn mix(r: u8, g: u8, b: u8, tr: u8, tg: u8, tb: u8, toward: f64) -> (u8, u8, u8) {
    let blend = |a: u8, b: u8| (a as f64 * (1.0 - toward) + b as f64 * toward).round() as u8;
    (blend(r, tr), blend(g, tg), blend(b, tb))
}

fn channel_linear(c: u8) -> f64 {
    let s = c as f64 / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(r: u8, g: u8, b: u8) -> f64 {
    0.2126 * channel_linear(r) + 0.7152 * channel_linear(g) + 0.0722 * channel_linear(b)
}

fn composite(fg: u8, bg: u8, alpha: f64) -> u8 {
    (fg as f64 * alpha + bg as f64 * (1.0 - alpha)).round() as u8
}

/// Light text on the tinted scrim. The scrim stays mostly the dark shell.
pub fn scrim_contrast(r: u8, g: u8, b: u8) -> f64 {
    let sr = composite(r, 9, 0.28);
    let sg = composite(g, 11, 0.28);
    let sb = composite(b, 15, 0.28);
    let text = relative_luminance(243, 245, 247);
    let bg = relative_luminance(sr, sg, sb);
    (text.max(bg) + 0.05) / (text.min(bg) + 0.05)
}

pub fn accent_from_file(path: &std::path::Path) -> Option<(u8, u8, u8)> {
    let image = image::open(path).ok()?;
    let small = image.resize(24, 24, image::imageops::FilterType::Triangle);
    let pixels: Vec<(u8, u8, u8)> = small
        .to_rgb8()
        .pixels()
        .map(|pixel| (pixel[0], pixel[1], pixel[2]))
        .collect();
    Some(accent_from_samples(&pixels))
}

/// On-disk cache of remote images, e.g. `~/.cache/neighbourhood-music/web-art`.
#[derive(Debug, Clone)]
pub struct ImageCache {
    dir: PathBuf,
    user_agent: String,
    /// An app's own older cache folder, still read so nothing already downloaded is fetched again.
    legacy: Option<PathBuf>,
}

impl ImageCache {
    /// `app_dir` like `"neighbourhood-video"`; files live in `~/.cache/<app_dir>/web-art`.
    pub fn new(app_dir: &str, user_agent: &str) -> Self {
        Self::at(
            dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join(app_dir).join("web-art"),
            user_agent,
        )
    }

    /// The cache every MDE app shares (`~/.cache/mde/web-art`, one file per picture, one key scheme): a picture fetched by the TV, the
    /// desktop Music or the desktop Video is fetched once. `legacy_app_dir` is the app's earlier private folder, read as a fallback.
    pub fn shared(legacy_app_dir: &str, user_agent: &str) -> Self {
        let base = dirs::cache_dir().unwrap_or_else(|| PathBuf::from("."));
        let mut c = Self::at(base.join("mde").join("web-art"), user_agent);
        c.legacy = Some(base.join(legacy_app_dir).join("web-art"));
        c
    }

    pub fn at(dir: PathBuf, user_agent: &str) -> Self {
        Self { dir, user_agent: user_agent.to_string(), legacy: None }
    }

    fn key_file(url: &str) -> String {
        format!("{}.img", hex::encode(md5::Md5::digest(stable_art_key(url).as_bytes())))
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// Cache file for `url` (auth query params are ignored, see [`stable_art_key`]).
    pub fn cache_path(&self, url: &str) -> PathBuf {
        let digest = md5::Md5::digest(stable_art_key(url).as_bytes());
        self.dir.join(format!("{}.img", hex::encode(digest)))
    }

    /// Return a local path only if the image was already downloaded.
    pub fn cached(&self, url: &str) -> Option<PathBuf> {
        let path = self.cache_path(url);
        if path.exists() {
            return Some(path);
        }
        self.legacy.as_ref().map(|d| d.join(Self::key_file(url))).filter(|p| p.exists())
    }

    /// Keep the shared folder (and this app's older private one) within `max_bytes` by deleting the oldest pictures first.
    /// Returns how many files were removed.
    pub fn trim(&self, max_bytes: u64) -> usize {
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
        for dir in std::iter::once(&self.dir).chain(self.legacy.iter()) {
            if let Ok(rd) = fs::read_dir(dir) {
                for e in rd.flatten() {
                    if let Ok(m) = e.metadata() {
                        if m.is_file() && e.path().extension().is_some_and(|x| x == "img") {
                            files.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()));
                        }
                    }
                }
            }
        }
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort();
        let mut removed = 0;
        for (_, size, path) in files {
            if total <= max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
                removed += 1;
            }
        }
        removed
    }

    /// Download remote artwork bytes into the cache as a local file.
    pub fn fetch(&self, url: &str) -> Result<PathBuf> {
        let path = self.cache_path(url);
        if let Some(have) = self.cached(url) {
            return Ok(have);
        }
        fs::create_dir_all(&self.dir)?;
        let resp = ureq::get(url)
            .set("User-Agent", &self.user_agent)
            .timeout(Duration::from_secs(8))
            .call()?;
        let mut bytes = Vec::new();
        resp.into_reader().read_to_end(&mut bytes)?;
        if !looks_like_image(&bytes) {
            bail!("cover response is not an image");
        }
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, &bytes)?;
        fs::rename(tmp, &path)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_cache_is_one_folder_for_all_apps_and_still_finds_an_apps_older_pictures() {
        let root = std::env::temp_dir().join(format!("mde-art-{}", std::process::id()));
        let (shared, old) = (root.join("mde").join("web-art"), root.join("old-app").join("web-art"));
        std::fs::create_dir_all(&old).unwrap();
        let mut c = ImageCache::at(shared.clone(), "t");
        c.legacy = Some(old.clone());
        let url = "http://x/cover.jpg";
        assert_eq!(c.cached(url), None);
        std::fs::write(old.join(ImageCache::key_file(url)), b"old").unwrap();
        assert_eq!(c.cached(url), Some(old.join(ImageCache::key_file(url))), "an older private copy is found, not fetched again");
        assert_eq!(c.cache_path(url).parent(), Some(shared.as_path()), "new pictures go to the shared folder");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trimming_deletes_the_oldest_pictures_first_until_the_folder_fits() {
        let root = std::env::temp_dir().join(format!("mde-trim-{}", std::process::id()));
        let c = ImageCache::at(root.clone(), "t");
        std::fs::create_dir_all(&root).unwrap();
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            let p = root.join(format!("{name}.img"));
            std::fs::write(&p, vec![0u8; 100]).unwrap();
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(1000 - i as u64 * 100);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        std::fs::write(root.join("notes.txt"), vec![0u8; 500]).unwrap();
        assert_eq!(c.trim(1000), 0, "already fits");
        assert_eq!(c.trim(150), 2, "the two oldest go");
        assert!(!root.join("a.img").exists() && !root.join("b.img").exists() && root.join("c.img").exists() && root.join("notes.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cover_cache_key_keeps_id_and_ignores_auth() {
        let a = "http://172.20.0.2:4040/rest/getCoverArt.view?u=admin&t=aaaabbbbccccddddeeeeffffaaaabbbb&s=0123456789ab&v=1.15.0&c=NeighbourhoodMusic&f=json&id=al-1";
        let b = "http://172.20.0.2:4040/rest/getCoverArt.view?u=admin&t=11112222333344445555666677778888&s=zzzzzzzzzzzz&v=1.15.0&c=NeighbourhoodMusic&f=json&id=al-1&size=240";
        let c = "http://172.20.0.2:4040/rest/getCoverArt.view?u=admin&t=11112222333344445555666677778888&s=zzzzzzzzzzzz&v=1.15.0&c=NeighbourhoodMusic&f=json&id=al-2";
        assert_eq!(stable_art_key(a), stable_art_key(b));
        assert_ne!(stable_art_key(a), stable_art_key(c));
        assert!(stable_art_key(a).contains("id=al-1"));
        let cache = ImageCache::at(std::env::temp_dir().join("nmc-test"), "test");
        assert_eq!(cache.cache_path(a), cache.cache_path(b));
    }

    #[test]
    fn accent_follows_the_cover_and_keeps_light_text() {
        let red = accent_from_samples(&[(180, 30, 40); 16]);
        assert!(red.0 > red.1 && red.0 > red.2, "{red:?}");
        for sample in [
            accent_from_samples(&[(0, 0, 0); 8]),
            accent_from_samples(&[(255, 255, 255); 8]),
            red,
            accent_from_samples(&[(20, 180, 90); 8]),
        ] {
            let contrast = scrim_contrast(sample.0, sample.1, sample.2);
            assert!(contrast >= 4.5, "{sample:?} contrast {contrast}");
        }
    }

    #[test]
    fn accent_from_a_png_matches_its_color() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("a.png");
        image::RgbImage::from_pixel(16, 16, image::Rgb([20, 40, 180])).save(&path).unwrap();
        let (r, g, b) = accent_from_file(&path).unwrap();
        assert!(b > r && b > g, "{r} {g} {b}");
    }

    #[test]
    fn rejects_non_images() {
        assert!(!looks_like_image(b"<html>nope</html>"));
        let mut png = b"\x89PNG".to_vec();
        png.extend(std::iter::repeat(0).take(40));
        assert!(looks_like_image(&png));
    }
}
