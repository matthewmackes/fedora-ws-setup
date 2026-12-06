//! Embedding cover art and lyrics into audio files (EPIC-SYNC S109), by the rules the owner set: only art and lyrics, only where the
//! file has none, never in place (a copy is tagged and then renamed over the original), never a file that is read-only or was changed
//! a moment ago (it may be open elsewhere), and never when the off switch is on.
//!
//! The off switch is a file named `tag-writing-off` in the MDE data folder. Used by the apps that hold local files (the TV only
//! streams from the server, so it has none to write).

use anyhow::{Context, Result};
use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::{ItemKey, Tag};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Written { art: bool, lyrics: bool },
    Skipped(&'static str),
}

pub fn off_switch() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("mde").join("tag-writing-off")
}

/// A file changed less than this long ago is left alone: something may still be writing it.
const SETTLE: Duration = Duration::from_secs(10);

fn mime_of(bytes: &[u8]) -> Option<MimeType> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(MimeType::Jpeg)
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some(MimeType::Png)
    } else {
        None
    }
}

/// Add `art` (JPEG or PNG bytes) and `lyrics` to the file at `path` where it has none. `switch` is the off-switch file.
pub fn embed_with(path: &Path, art: Option<&[u8]>, lyrics: Option<&str>, switch: &Path) -> Result<Outcome> {
    if switch.exists() {
        return Ok(Outcome::Skipped("tag writing is switched off"));
    }
    let meta = std::fs::metadata(path).with_context(|| format!("read {}", path.display()))?;
    if !meta.is_file() || meta.permissions().readonly() {
        return Ok(Outcome::Skipped("the file is read-only"));
    }
    if meta.modified().ok().and_then(|m| SystemTime::now().duration_since(m).ok()).is_some_and(|age| age < SETTLE) {
        return Ok(Outcome::Skipped("the file changed a moment ago"));
    }
    let art = art.filter(|b| mime_of(b).is_some());
    let lyrics = lyrics.map(str::trim).filter(|l| !l.is_empty());
    if art.is_none() && lyrics.is_none() {
        return Ok(Outcome::Skipped("nothing to add"));
    }

    // Work on a copy next to the original (same folder, so the rename stays on one disk).
    // The real extension stays last, so the tag library recognises the format from it.
    let stem = path.file_stem().and_then(|n| n.to_str()).unwrap_or("audio");
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("audio");
    let tmp = path.with_file_name(format!("{stem}.mde-tmp.{ext}"));
    std::fs::copy(path, &tmp).with_context(|| format!("copy {}", path.display()))?;
    let result = (|| -> Result<Outcome> {
        let mut tagged = lofty::read_from_path(&tmp).context("read the tags")?;
        let tag_type = tagged.primary_tag_type();
        if tagged.primary_tag().is_none() {
            tagged.insert_tag(Tag::new(tag_type));
        }
        let tag = tagged.primary_tag_mut().context("no tag")?;
        let (mut wrote_art, mut wrote_lyrics) = (false, false);
        if let Some(bytes) = art {
            if tag.pictures().is_empty() {
                tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(mime_of(bytes).context("image type")?), None, bytes.to_vec()));
                wrote_art = true;
            }
        }
        if let Some(text) = lyrics {
            if tag.get_string(&ItemKey::Lyrics).is_none() {
                tag.insert_text(ItemKey::Lyrics, text.to_string());
                wrote_lyrics = true;
            }
        }
        if !wrote_art && !wrote_lyrics {
            return Ok(Outcome::Skipped("the file already has them"));
        }
        tagged.save_to_path(&tmp, WriteOptions::default()).context("write the tags")?;
        std::fs::File::open(&tmp)?.sync_all()?;
        std::fs::set_permissions(&tmp, meta.permissions())?;
        std::fs::rename(&tmp, path).context("replace the original")?;
        Ok(Outcome::Written { art: wrote_art, lyrics: wrote_lyrics })
    })();
    if result.is_err() || matches!(result, Ok(Outcome::Skipped(_))) {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

pub fn embed(path: &Path, art: Option<&[u8]>, lyrics: Option<&str>) -> Result<Outcome> {
    embed_with(path, art, lyrics, &off_switch())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::file::AudioFile;

    /// A few MPEG-1 Layer III frames (128 kbit/s, 44.1 kHz): enough for a tag library to accept as an MP3.
    fn tiny_mp3() -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..8 {
            out.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
            out.extend(std::iter::repeat(0u8).take(413));
        }
        out
    }

    fn jpeg() -> Vec<u8> {
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0];
        j.resize(300, 1);
        j
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mde-tagwrite-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn aged(path: &Path) {
        let t = SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options().write(true).open(path).unwrap().set_modified(t).unwrap();
    }

    #[test]
    fn art_and_lyrics_are_added_once_and_the_original_is_replaced_whole() {
        let d = temp_dir("add");
        let f = d.join("song.mp3");
        std::fs::write(&f, tiny_mp3()).unwrap();
        aged(&f);
        let none = d.join("no-such-switch");
        assert_eq!(embed_with(&f, Some(&jpeg()), Some("la la la"), &none).unwrap(), Outcome::Written { art: true, lyrics: true });
        let tagged = lofty::read_from_path(&f).unwrap();
        let tag = tagged.primary_tag().unwrap();
        assert_eq!((tag.pictures().len(), tag.get_string(&ItemKey::Lyrics)), (1, Some("la la la")));
        assert!(tagged.properties().duration().as_millis() > 0 || tagged.properties().audio_bitrate().is_some(), "still audio");
        assert!(!std::fs::read_dir(&d).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".mde-tmp.")), "no temp left behind");
        // Again: it already has them, nothing is rewritten.
        aged(&f);
        assert_eq!(embed_with(&f, Some(&jpeg()), Some("different"), &none).unwrap(), Outcome::Skipped("the file already has them"));
        assert_eq!(lofty::read_from_path(&f).unwrap().primary_tag().unwrap().get_string(&ItemKey::Lyrics), Some("la la la"), "existing lyrics are never replaced");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_off_switch_a_read_only_file_a_fresh_file_and_a_bad_image_are_all_left_alone() {
        let d = temp_dir("skip");
        let f = d.join("a.mp3");
        std::fs::write(&f, tiny_mp3()).unwrap();
        let before = std::fs::read(&f).unwrap();
        let switch = d.join("tag-writing-off");
        // Fresh: changed a moment ago.
        assert_eq!(embed_with(&f, Some(&jpeg()), None, &d.join("x")).unwrap(), Outcome::Skipped("the file changed a moment ago"));
        aged(&f);
        std::fs::write(&switch, b"").unwrap();
        assert_eq!(embed_with(&f, Some(&jpeg()), None, &switch).unwrap(), Outcome::Skipped("tag writing is switched off"));
        std::fs::remove_file(&switch).unwrap();
        assert_eq!(embed_with(&f, Some(b"not an image"), None, &switch).unwrap(), Outcome::Skipped("nothing to add"));
        let mut perms = std::fs::metadata(&f).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&f, perms.clone()).unwrap();
        assert_eq!(embed_with(&f, Some(&jpeg()), None, &switch).unwrap(), Outcome::Skipped("the file is read-only"));
        perms.set_readonly(false);
        std::fs::set_permissions(&f, perms).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), before, "untouched through all of that");
        let _ = std::fs::remove_dir_all(&d);
    }
}
