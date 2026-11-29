//! Offline YouTube downloads: the SAME streams the player would choose (hardware-decodable, SDR),
//! fetched and joined into one MP4 by yt-dlp + ffmpeg.

use crate::youtube::Choice;
use anyhow::{bail, Context, Result};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// yt-dlp's `-f` for a choice: the exact video format id, plus the audio one when separate.
pub fn format_arg(c: &Choice) -> String {
    match &c.audio_id {
        Some(a) => format!("{}+{}", c.video_id, a),
        None => c.video_id.clone(),
    }
}

/// "[download]  45.2% of  20.00MiB at ..." → 45.2
pub fn parse_progress(line: &str) -> Option<f32> {
    let rest = line.strip_prefix("[download]")?.trim_start();
    let pct = rest.split('%').next()?.trim();
    pct.parse::<f32>().ok().filter(|p| (0.0..=100.0).contains(p))
}

/// Make a title safe to use in a file name.
pub fn file_stem(title: &str, video_id: &str) -> String {
    let t = crate::downloads::safe_name(title);
    let t: String = t.chars().take(80).collect();
    format!("{} [{video_id}]", t.trim())
}

/// Download `video_id` as `<dir>/<title> [id].mp4`. `on_progress` gets 0–100; `cancel` is polled.
pub fn download(video_id: &str, choice: &Choice, title: &str, dir: &Path, mut on_progress: impl FnMut(f32), cancel: impl Fn() -> bool) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let stem = file_stem(title, video_id);
    let target = dir.join(format!("{stem}.mp4"));
    let template = dir.join(format!("{stem}.%(ext)s"));
    let mut child = mde_media_core::ytdlp::command()
        .args(["-f", &format_arg(choice), "--merge-output-format", "mp4", "--no-playlist", "--no-warnings", "--newline", "--continue", "-o"])
        .arg(&template)
        .args(["--", &format!("https://www.youtube.com/watch?v={video_id}")])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("starting yt-dlp")?;
    let stdout = child.stdout.take().context("no output from yt-dlp")?;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(p) = parse_progress(&line) {
            on_progress(p);
        }
        if cancel() {
            let _ = child.kill();
            let _ = child.wait();
            bail!("download cancelled (partial files are kept so it can resume)");
        }
    }
    let status = child.wait()?;
    if !status.success() {
        bail!("yt-dlp could not download this video");
    }
    if !target.exists() {
        bail!("the download finished but {} was not produced", target.display());
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::youtube::Streams;

    fn choice(audio: Option<&str>) -> Choice {
        Choice { streams: Streams { video: "u".into(), audio: audio.map(str::to_string).map(|_| "a".into()) }, video_id: "137".into(), audio_id: audio.map(str::to_string), height: 1080, family: "h264".into() }
    }

    #[test]
    fn format_argument_joins_video_and_audio_ids_and_progress_lines_parse() {
        // Merged from `format_argument_joins_video_and_audio_ids` and `progress_lines_parse`; each runs in its own closure.
        (|| {
        assert_eq!(format_arg(&choice(Some("140"))), "137+140");
        assert_eq!(format_arg(&choice(None)), "137");
    })();
        (|| {
        assert_eq!(parse_progress("[download]  45.2% of   20.00MiB at    5.00MiB/s ETA 00:02"), Some(45.2));
        assert_eq!(parse_progress("[download] 100% of 20.00MiB in 00:04"), Some(100.0));
        assert_eq!(parse_progress("[download] Destination: x.mp4"), None);
        assert_eq!(parse_progress("[youtube] Extracting URL"), None);
        assert_eq!(parse_progress("[download] 250% of x"), None, "out-of-range is rejected");
    })();
    }

    #[test]
    fn file_names_are_safe_and_bounded() {
        let s = file_stem("../../etc/passwd: a \"title\" / with * chars", "abc123");
        assert!(!s.contains('/') && !s.contains('"') && !s.contains('*') && !s.starts_with('.'), "{s}");
        assert!(s.ends_with("[abc123]"));
        assert!(file_stem(&"x".repeat(500), "id").len() < 100);
    }
}
