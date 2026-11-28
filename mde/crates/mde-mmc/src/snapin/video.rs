//! Neighbourhood Video snap-in (W790): is it running, what is playing, how much space it uses, whether
//! yt-dlp is healthy. Read-only except "Clear cache".

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::SnapIn;
use crate::model::{ActionItem, Property, ResultRow, ResultsView, SummaryChip, TreeNode, Tone};

const PORT: u16 = 3848;

pub struct Video;

/// `GET /status` on the app's local control API; `None` when it is not running.
fn status() -> Option<serde_json::Value> {
    let addr: SocketAddr = ([127, 0, 0, 1], PORT).into();
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(800))).ok()?;
    s.write_all(b"GET /status HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").ok()?;
    let mut text = String::new();
    s.read_to_string(&mut text).ok()?;
    parse_status(&text)
}

/// The JSON body of an HTTP response.
fn parse_status(http: &str) -> Option<serde_json::Value> {
    serde_json::from_str(http.split("\r\n\r\n").nth(1)?).ok()
}

/// "Sintel — 12:03 of 14:48" or "Idle".
fn describe(v: &serde_json::Value) -> String {
    let title = v["item"]["title"].as_str().unwrap_or("");
    if title.is_empty() {
        return "Idle".into();
    }
    let clock = |s: f64| format!("{}:{:02}", s as u64 / 60, s as u64 % 60);
    let pos = v["position"].as_f64().unwrap_or(0.0);
    let state = if v["playing"].as_bool().unwrap_or(false) { "Playing" } else { "Paused" };
    match v["duration"].as_f64() {
        Some(d) if d > 0.0 => format!("{state}: {title} — {} of {}", clock(pos), clock(d)),
        _ => format!("{state}: {title} — {}", clock(pos)),
    }
}

fn dir_bytes(p: &Path) -> u64 {
    std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

fn human(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.1} GB", b as f64 / 1e9)
    } else if b >= 1_000_000 {
        format!("{} MB", b / 1_000_000)
    } else {
        format!("{} KB", b / 1000)
    }
}

fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_default().join("neighbourhood-video")
}

fn downloads_dir() -> PathBuf {
    dirs::video_dir().unwrap_or_default().join("Neighbourhood")
}

/// Version string of the yt-dlp the app would use (its own updated copy first, then the system one).
fn ytdlp_version() -> String {
    let local = dirs::data_dir().unwrap_or_default().join("neighbourhood-video").join("bin").join("yt-dlp");
    for bin in [local.to_string_lossy().to_string(), "yt-dlp".to_string()] {
        if let Ok(o) = std::process::Command::new(&bin).arg("--version").output() {
            if o.status.success() {
                return format!("{} ({})", String::from_utf8_lossy(&o.stdout).trim(), if bin == "yt-dlp" { "system" } else { "updated copy" });
            }
        }
    }
    "not installed".into()
}

impl SnapIn for Video {
    fn key(&self) -> &'static str {
        "video"
    }
    fn name(&self) -> &'static str {
        "Neighbourhood Video"
    }
    fn icon(&self) -> &'static str {
        "video-display"
    }
    fn description(&self) -> &'static str {
        "Playback, cache, downloads and yt-dlp"
    }
    fn root(&self) -> TreeNode {
        TreeNode::new("video", "Neighbourhood Video", "video-display", "video")
    }
    fn results(&self, _node_id: &str) -> ResultsView {
        let st = status();
        let (cache, dl) = (dir_bytes(&cache_dir()), dir_bytes(&downloads_dir()));
        let running = st.is_some();
        let rows = vec![
            ("State", if running { "Running".to_string() } else { "Not running".to_string() }),
            ("Playback", st.as_ref().map(describe).unwrap_or_else(|| "—".into())),
            ("Cache", human(cache)),
            ("Downloads", human(dl)),
            ("yt-dlp", ytdlp_version()),
        ];
        ResultsView {
            columns: vec!["Item".into(), "Value".into()],
            rows: rows.iter().map(|(k, v)| ResultRow { id: k.to_string(), icon: "video-display".into(), cells: vec![k.to_string(), v.clone()] }).collect(),
            summaries: vec![SummaryChip::new("App", if running { "running" } else { "stopped" }).tone(if running { Tone::Good } else { Tone::Neutral }), SummaryChip::new("Cache", human(cache)), SummaryChip::new("Downloads", human(dl))],
            properties: rows.iter().map(|(k, v)| Property::new(*k, v.clone())).collect(),
            status: "Neighbourhood Video".into(),
            ..Default::default()
        }
    }
    fn actions(&self, _: &str, _: Option<&str>) -> Vec<ActionItem> {
        vec![ActionItem::new("refresh", "Refresh"), ActionItem::new("clear-cache", "Clear cache").destructive()]
    }
    fn run_action(&self, _: &str, action_id: &str, _: Option<&str>, _: Option<&str>) -> Result<String, String> {
        match action_id {
            "refresh" => Ok("Refreshed".into()),
            "clear-cache" => {
                let dir = cache_dir();
                // Only ever the app's own cache folder, never a parent.
                if dir.file_name().map(|n| n != "neighbourhood-video").unwrap_or(true) {
                    return Err("Refusing to clear an unexpected folder".into());
                }
                let before = dir_bytes(&dir);
                match std::fs::remove_dir_all(&dir) {
                    Ok(()) => Ok(format!("Cleared {}", human(before))),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok("Cache was already empty".into()),
                    Err(e) => Err(format!("Could not clear the cache: {e}")),
                }
            }
            _ => Err(format!("Unknown action {action_id}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_json_is_read_from_an_http_reply_and_described() {
        let http = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"playing\":true,\"position\":723.4,\"duration\":888.0,\"item\":{\"title\":\"Sintel\"}}";
        let v = parse_status(http).unwrap();
        assert_eq!(describe(&v), "Playing: Sintel — 12:03 of 14:48");
        let paused = serde_json::json!({"playing": false, "position": 5.0, "item": {"title": "Live"}});
        assert_eq!(describe(&paused), "Paused: Live — 0:05");
        assert_eq!(describe(&serde_json::json!({"playing": false, "item": {"title": ""}})), "Idle");
        assert!(parse_status("HTTP/1.1 500\r\n\r\nnot json").is_none() && parse_status("garbage").is_none());
    }

    #[test]
    fn sizes_are_summed_recursively_and_formatted() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("a/b")).unwrap();
        std::fs::write(d.path().join("a/b/x"), vec![0u8; 3000]).unwrap();
        std::fs::write(d.path().join("y"), vec![0u8; 2000]).unwrap();
        assert_eq!(dir_bytes(d.path()), 5000);
        assert_eq!(dir_bytes(&d.path().join("missing")), 0);
        assert_eq!((human(2_500_000_000).as_str(), human(42_000_000).as_str(), human(5000).as_str()), ("2.5 GB", "42 MB", "5 KB"));
    }

    #[test]
    fn the_snapin_lists_its_rows_and_actions() {
        let s = Video;
        assert_eq!(s.key(), "video");
        let r = s.results("video");
        assert!(r.rows.iter().any(|x| x.id == "State") && r.rows.iter().any(|x| x.id == "yt-dlp"));
        let a = s.actions("video", None);
        assert!(a.iter().any(|x| x.id == "clear-cache" && x.destructive));
        assert!(s.run_action("video", "nonsense", None, None).is_err());
    }
}
