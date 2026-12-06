//! The Home wallpaper: Bing's image of the day, kept in the cache and refreshed every 24 hours (and whenever it is missing).
//! Parsing and the checks on what is downloaded are pure and tested against the API's real response shape; [`fetch`] does
//! the two HTTPS requests. Only a path under `https://www.bing.com/th?id=` is ever fetched, a download must look like a JPEG
//! of a sane size before it replaces the old picture, and a failure (offline, Bing changed) just keeps what is there.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const API: &str = "https://www.bing.com/HPImageArchive.aspx?format=js&idx=0&n=1&mkt=en-US";
pub const HOST: &str = "https://www.bing.com";
/// How often Bing is asked whether today's picture has changed (its picture changes once a day, at a time that is not ours). The
/// answer is a few hundred bytes; the picture itself is only downloaded when its date is new.
pub const MAX_AGE_SECS: i64 = 3 * 3600;
const MIN_BYTES: usize = 30_000;
const MAX_BYTES: usize = 12 * 1024 * 1024;

/// What the cache remembers about the picture, shown as the credit line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Meta {
    pub fetched_at: i64,
    /// `YYYYMMDD`, Bing's date for the picture.
    pub start_date: String,
    pub title: String,
    pub copyright: String,
}

impl Meta {
    /// `Dawn over Valletta: The historic city of Valletta, Malta (© ...)`; the title alone if there is no copyright.
    pub fn credit(&self) -> String {
        match (self.title.trim(), self.copyright.trim()) {
            ("", "") => String::new(),
            (t, "") => t.to_string(),
            ("", c) => c.to_string(),
            (t, c) => format!("{t}: {c}"),
        }
    }
}

/// From the archive JSON: the picture's path, and its metadata (fetch time filled in by the caller).
pub fn parse_archive(text: &str) -> Option<(String, Meta)> {
    let v: Value = serde_json::from_str(text).ok()?;
    let img = v["images"].as_array()?.first()?;
    let path = img["url"].as_str()?.to_string();
    let s = |k: &str| img[k].as_str().unwrap_or("").to_string();
    Some((path, Meta { fetched_at: 0, start_date: s("startdate"), title: s("title"), copyright: s("copyright") }))
}

/// The absolute URL for a path from the archive: only `/th?id=...` on Bing itself, plain characters only.
pub fn image_url(path: &str) -> Option<String> {
    let ok_chars = path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/?=&._-%".contains(&b));
    (path.starts_with("/th?id=") && path.len() <= 300 && ok_chars && !path.contains("..")).then(|| format!("{HOST}{path}"))
}

/// A real JPEG of a believable size (an error page or a tiny placeholder must never replace the wallpaper).
pub fn looks_like_jpeg(bytes: &[u8]) -> bool {
    (MIN_BYTES..=MAX_BYTES).contains(&bytes.len()) && bytes.starts_with(&[0xFF, 0xD8, 0xFF])
}

/// Ask Bing again? Yes when there is no record, or the last look was [`MAX_AGE_SECS`] ago (a clock that went backwards counts as old).
pub fn needs_refresh(fetched_at: Option<i64>, now: i64) -> bool {
    match fetched_at {
        None => true,
        Some(t) => now < t || now - t >= MAX_AGE_SECS,
    }
}

pub fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join(crate::keymap_file::DIR).join("wallpaper"))
}

pub fn image_path(dir: &Path) -> PathBuf {
    dir.join("bing.jpg")
}

fn meta_path(dir: &Path) -> PathBuf {
    dir.join("bing.json")
}

pub fn load_meta(dir: &Path) -> Option<Meta> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(meta_path(dir)).ok()?).ok()?;
    Some(Meta { fetched_at: v["fetched_at"].as_i64()?, start_date: v["start_date"].as_str().unwrap_or("").into(), title: v["title"].as_str().unwrap_or("").into(), copyright: v["copyright"].as_str().unwrap_or("").into() })
}

/// The picture on disk and its record, when both are there.
pub fn current(dir: &Path) -> Option<(PathBuf, Meta)> {
    let img = image_path(dir);
    std::fs::metadata(&img).ok().filter(|m| m.is_file() && m.len() as usize >= MIN_BYTES)?;
    Some((img, load_meta(dir)?))
}

/// Write the picture and its record atomically (the old picture stays until the new one is complete).
pub fn store(dir: &Path, jpeg: &[u8], meta: &Meta) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("bing.jpg.tmp");
    std::fs::write(&tmp, jpeg)?;
    std::fs::rename(&tmp, image_path(dir))?;
    let m = json!({ "fetched_at": meta.fetched_at, "start_date": meta.start_date, "title": meta.title, "copyright": meta.copyright });
    let mt = dir.join("bing.json.tmp");
    std::fs::write(&mt, m.to_string())?;
    std::fs::rename(&mt, meta_path(dir))
}

fn get(url: &str, timeout: Duration, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let resp = ureq::get(url).set("User-Agent", "mde-tv").timeout(timeout).call().map_err(|e| format!("{e}"))?;
    let mut buf = Vec::new();
    resp.into_reader().take(limit as u64 + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.len() > limit {
        return Err("the download was larger than allowed".into());
    }
    Ok(buf)
}

/// Is `new` the picture already on disk (same Bing date)? Then only the time of the look is updated.
pub fn same_picture(existing: Option<&Meta>, new: &Meta) -> bool {
    existing.is_some_and(|m| !new.start_date.is_empty() && m.start_date == new.start_date)
}

fn store_meta(dir: &Path, meta: &Meta) -> std::io::Result<()> {
    let m = json!({ "fetched_at": meta.fetched_at, "start_date": meta.start_date, "title": meta.title, "copyright": meta.copyright });
    let mt = dir.join("bing.json.tmp");
    std::fs::write(&mt, m.to_string())?;
    std::fs::rename(&mt, meta_path(dir))
}

/// Download today's picture into `dir`. Returns its record, or why it could not (the old picture is untouched).
pub fn fetch(dir: &Path, now: i64) -> Result<Meta, String> {
    let json = get(API, Duration::from_secs(15), 256 * 1024)?;
    let (path, mut meta) = parse_archive(&String::from_utf8_lossy(&json)).ok_or("Bing's answer was not what was expected")?;
    // The same picture as the one on disk: note that Bing was asked, download nothing.
    if let Some((_, have)) = current(dir) {
        if same_picture(Some(&have), &meta) {
            meta.fetched_at = now;
            store_meta(dir, &meta).map_err(|e| e.to_string())?;
            return Ok(meta);
        }
    }
    let url = image_url(&path).ok_or("Bing named a picture address that is not allowed")?;
    let jpeg = get(&url, Duration::from_secs(60), MAX_BYTES)?;
    if !looks_like_jpeg(&jpeg) {
        return Err("the download was not a usable JPEG".into());
    }
    meta.fetched_at = now;
    store(dir, &jpeg, &meta).map_err(|e| e.to_string())?;
    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real shape of the archive answer (shortened).
    const REAL: &str = r#"{"images":[{"startdate":"20261202","fullstartdate":"202612020800","enddate":"20261203","url":"/th?id=OHR.ValettaSunrise_EN-US6993641480_1920x1080.jpg&rf=LaDigue_1920x1080.jpg&pid=hp","urlbase":"/th?id=OHR.ValettaSunrise_EN-US6993641480","copyright":"The historic city of Valletta, Malta (© RudyBalasko/Getty Images)","title":"Dawn over Valletta","wp":true}],"tooltips":{"loading":"Loading..."}}"#;

    #[test]
    fn the_real_archive_answer_gives_the_path_title_copyright_and_date() {
        let (path, meta) = parse_archive(REAL).unwrap();
        assert_eq!(path, "/th?id=OHR.ValettaSunrise_EN-US6993641480_1920x1080.jpg&rf=LaDigue_1920x1080.jpg&pid=hp");
        assert_eq!((meta.title.as_str(), meta.start_date.as_str()), ("Dawn over Valletta", "20261202"));
        assert!(meta.copyright.contains('\u{a9}'));
        assert_eq!(meta.credit(), "Dawn over Valletta: The historic city of Valletta, Malta (\u{a9} RudyBalasko/Getty Images)");
        for junk in ["", "not json", "{}", r#"{"images":[]}"#, r#"{"images":[{"title":"x"}]}"#] {
            assert!(parse_archive(junk).is_none(), "{junk:?}");
        }
        assert_eq!(Meta { title: "T".into(), ..Default::default() }.credit(), "T");
        assert_eq!(Meta::default().credit(), "");
    }

    #[test]
    fn only_a_plain_path_on_bing_itself_is_ever_fetched() {
        assert_eq!(image_url("/th?id=OHR.X_EN-US1_1920x1080.jpg&rf=a_1920x1080.jpg&pid=hp").as_deref(), Some("https://www.bing.com/th?id=OHR.X_EN-US1_1920x1080.jpg&rf=a_1920x1080.jpg&pid=hp"));
        for bad in ["", "https://evil.example/th?id=x", "//evil.example/th?id=x", "/other?id=x", "/th?id=../../etc/passwd", "/th?id=a b", "/th?id=a;rm", "/th?id=\u{e9}", &format!("/th?id={}", "a".repeat(400))] {
            assert_eq!(image_url(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_download_must_look_like_a_jpeg_of_a_believable_size_to_replace_the_wallpaper() {
        let mut ok = vec![0xFF, 0xD8, 0xFF, 0xE0];
        ok.resize(200_000, 0);
        assert!(looks_like_jpeg(&ok));
        assert!(!looks_like_jpeg(b"<html>error</html>"), "an error page");
        assert!(!looks_like_jpeg(&ok[..1000]), "a tiny placeholder");
        let mut png = vec![0x89, b'P', b'N', b'G'];
        png.resize(200_000, 0);
        assert!(!looks_like_jpeg(&png));
        let mut huge = ok.clone();
        huge.resize(MAX_BYTES + 1, 0);
        assert!(!looks_like_jpeg(&huge));
    }

    #[test]
    fn it_asks_bing_again_when_missing_three_hours_old_or_the_clock_went_backwards_and_not_before() {
        let now = 1_000_000;
        assert!(needs_refresh(None, now));
        assert!(!needs_refresh(Some(now - 3600), now));
        assert!(needs_refresh(Some(now - 4 * 3600), now), "a day-old answer is long out of date: Bing changes its picture daily");
        assert!(!needs_refresh(Some(now - MAX_AGE_SECS + 1), now));
        assert!(needs_refresh(Some(now - MAX_AGE_SECS), now));
        assert!(needs_refresh(Some(now + 500), now), "a record from the future is not trusted");
    }

    #[test]
    fn the_same_bing_date_is_not_downloaded_again_but_a_new_date_is() {
        let have = Meta { start_date: "20261205".into(), ..Default::default() };
        assert!(same_picture(Some(&have), &Meta { start_date: "20261205".into(), ..Default::default() }));
        assert!(!same_picture(Some(&have), &Meta { start_date: "20261206".into(), ..Default::default() }));
        assert!(!same_picture(None, &have));
        assert!(!same_picture(Some(&Meta::default()), &Meta::default()), "no date: never trusted as the same");
    }

    #[test]
    fn the_cache_keeps_the_old_picture_until_a_new_one_is_complete_and_round_trips() {
        let d = std::env::temp_dir().join(format!("mde-tv-bing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert!(current(&d).is_none());
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        jpeg.resize(50_000, 1);
        let meta = Meta { fetched_at: 123, start_date: "20261202".into(), title: "T".into(), copyright: "C".into() };
        store(&d, &jpeg, &meta).unwrap();
        let (path, got) = current(&d).unwrap();
        assert_eq!((got, std::fs::read(&path).unwrap().len()), (meta.clone(), 50_000));
        // A newer one replaces it whole.
        let meta2 = Meta { fetched_at: 456, title: "T2".into(), ..meta };
        store(&d, &jpeg, &meta2).unwrap();
        assert_eq!(current(&d).unwrap().1.fetched_at, 456);
        // A picture with no record (or a truncated file) is not "current".
        std::fs::remove_file(meta_path(&d)).unwrap();
        assert!(current(&d).is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    /// Real network: `cargo test -p mde-tv -- --ignored real_fetch --nocapture`.
    #[test]
    #[ignore]
    fn real_fetch_downloads_todays_picture() {
        let d = std::env::temp_dir().join(format!("mde-tv-bing-real-{}", std::process::id()));
        let meta = fetch(&d, 1).expect("fetched");
        eprintln!("credit: {}", meta.credit());
        let (p, _) = current(&d).unwrap();
        eprintln!("saved {} ({} bytes)", p.display(), std::fs::metadata(&p).unwrap().len());
        let _ = std::fs::remove_dir_all(d);
    }
}
