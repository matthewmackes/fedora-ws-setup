//! The cache worker (EPIC-CACHE C2): takes jobs from the queue and fetches them, one child process each, with progress, pause and
//! cancel, fewer jobs while something plays, and the oldest things deleted when the disk budget is full.
//!
//! * YouTube: `yt-dlp` (every yt-dlp command here asks for English), best single file up to 1080p.
//! * A stream address (`.m3u8`): the in-process recorder (`mde_media_core::hlsrec`) appends the stream's segments as they are (no
//!   re-encoding, ad breaks left out where marked) until the programme ends.
//! * Anything else: `curl`.
//!
//! Requests can also be dropped as small JSON files in `cache-inbox/` beside the queue (used by tests and other tools).

use mde_media_core::cachejobs::{self, Job, Kind, Queue, State};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

static QUEUE: OnceLock<Mutex<Queue>> = OnceLock::new();
static PLAYING: AtomicBool = AtomicBool::new(false);

fn queue() -> &'static Mutex<Queue> {
    QUEUE.get_or_init(|| Mutex::new(Queue::load(&Queue::default_path())))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn cache_dir() -> PathBuf {
    Queue::default_path().with_file_name("cache")
}

fn inbox_dir() -> PathBuf {
    Queue::default_path().with_file_name("cache-inbox")
}

/// How much of the disk the cache may fill, in percent (file `cache-fill-pct` beside the queue; default 20).
fn fill_pct() -> u64 {
    std::fs::read_to_string(Queue::default_path().with_file_name("cache-fill-pct")).ok().and_then(|t| t.trim().parse().ok()).filter(|p| (1..=95).contains(p)).unwrap_or(20)
}

/// The main window says whether something is playing: while it is, only one job runs and downloads are rate-limited.
pub fn set_playing(on: bool) {
    PLAYING.store(on, Ordering::Relaxed);
}

/// Queue a recording or download (nothing is fetched twice). Returns the job id.
pub fn enqueue(kind: Kind, title: &str, source: &str, channel: Option<&str>, secs: Option<u64>) -> u64 {
    let Ok(mut q) = queue().lock() else { return 0 };
    let id = match secs {
        Some(s) => q.add_timed(kind, title, source, channel, s, now()),
        None => q.add(kind, title, source, channel, now()),
    };
    q.save(&Queue::default_path());
    id
}

/// Schedule a programme from the Live guide.
pub fn enqueue_recording(channel_id: &str, title: &str, uri: &str, start: i64, end: i64) -> u64 {
    let Ok(mut q) = queue().lock() else { return 0 };
    let id = q.add_scheduled(title, uri, channel_id, start, end, now());
    q.save(&Queue::default_path());
    id
}

/// A copy of the queue for the widget and the Caching page.
pub fn snapshot() -> Vec<Job> {
    queue().lock().map(|q| q.jobs().to_vec()).unwrap_or_default()
}

/// Change the queue (pause, resume, cancel, priority, reorder, ...) and keep it.
pub fn edit(f: impl FnOnce(&mut Queue)) {
    if let Ok(mut q) = queue().lock() {
        f(&mut q);
        q.save(&Queue::default_path());
    }
}

fn safe_name(s: &str) -> String {
    let n: String = s.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    n.trim_matches('_').chars().take(60).collect()
}

fn command_for(j: &Job, out_stem: &std::path::Path, playing: bool) -> (Command, PathBuf) {
    if j.kind == Kind::Youtube {
        let mut c = mde_media_core::ytdlp::command();
        // The android client is the one that still hands out plain downloadable files on this box (the default fails with "format not available").
        c.args(["--extractor-args", "youtube:player_client=android", "-f", "b[height<=1080]/b", "--no-playlist", "--no-part", "--newline"]);
        if playing {
            c.args(["--limit-rate", "2M"]);
        }
        c.arg("-o").arg(format!("{}.%(ext)s", out_stem.display())).arg(&j.source);
        return (c, out_stem.to_path_buf());
    }
    let path = out_stem.with_extension("mp4");
    let mut c = Command::new("curl");
    c.args(["-sSL", "--fail", "-o"]).arg(&path);
    if playing {
        c.args(["--limit-rate", "2M"]);
    }
    c.arg(&j.source);
    (c, path)
}

fn file_size(stem: &std::path::Path) -> u64 {
    let (Some(dir), Some(name)) = (stem.parent(), stem.file_name().and_then(|n| n.to_str())) else { return 0 };
    std::fs::read_dir(dir).map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(name)).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()).unwrap_or(0)
}

fn biggest_file(stem: &std::path::Path) -> Option<PathBuf> {
    let (dir, name) = (stem.parent()?, stem.file_name()?.to_str()?);
    std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(name) && !e.file_name().to_string_lossy().ends_with(".part")).max_by_key(|e| e.metadata().map(|m| m.len()).unwrap_or(0)).map(|e| e.path())
}

/// One piece of work in progress: a child process (yt-dlp, curl) or the in-process HLS recorder.
enum Work {
    Proc(Child),
    Hls { stop: Arc<AtomicBool>, bytes: Arc<AtomicU64>, done: Arc<Mutex<Option<Result<f64, String>>>> },
}

struct Running {
    work: Work,
    stem: PathBuf,
    last_size: u64,
}

impl Running {
    fn halt(&mut self) {
        match &mut self.work {
            Work::Proc(c) => {
                let _ = c.kill();
                let _ = c.wait();
            }
            Work::Hls { stop, .. } => stop.store(true, Ordering::Relaxed),
        }
    }

    fn size(&self) -> u64 {
        match &self.work {
            Work::Proc(_) => file_size(&self.stem),
            Work::Hls { bytes, .. } => bytes.load(Ordering::Relaxed),
        }
    }

    /// `Some((ok, why))` once the work has ended.
    fn finished(&mut self, timed: bool) -> Option<(bool, String)> {
        match &mut self.work {
            Work::Hls { done, .. } => done.lock().ok().and_then(|d| d.clone()).map(|r| match r {
                Ok(_) => (true, String::new()),
                Err(e) => (false, e),
            }),
            Work::Proc(child) => {
                let status = child.try_wait().ok().flatten()?;
                let mut why = String::new();
                if let Some(mut err) = child.stderr.take() {
                    use std::io::Read;
                    let mut t = String::new();
                    let _ = err.read_to_string(&mut t);
                    why = t.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().chars().take(160).collect();
                }
                let _ = timed;
                Some((status.success(), why))
            }
        }
    }
}

/// Read requests dropped in the inbox.
fn read_inbox() {
    let Ok(rd) = std::fs::read_dir(inbox_dir()) else { return };
    for e in rd.flatten() {
        let path = e.path();
        if let Some(v) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
            let kind = match v["kind"].as_str() {
                Some("youtube") => Kind::Youtube,
                Some("live") => Kind::Live,
                _ => Kind::OnDemand,
            };
            if let Some(src) = v["source"].as_str() {
                enqueue(kind, v["title"].as_str().unwrap_or(src), src, v["channel"].as_str(), v["secs"].as_u64());
            }
        }
        let _ = std::fs::remove_file(&path);
    }
}

fn is_hls(j: &Job) -> bool {
    j.kind != Kind::Youtube && (j.source.contains(".m3u8") || j.source.contains("live-manifest"))
}

/// Start the worker. Call once at start-up.
pub fn start() {
    let _ = queue();
    std::thread::Builder::new()
        .name("cache-worker".into())
        .spawn(|| {
            let mut running: HashMap<u64, Running> = HashMap::new();
            loop {
                std::thread::sleep(Duration::from_secs(2));
                read_inbox();
                let playing = PLAYING.load(Ordering::Relaxed);
                let parallel = if playing { 1 } else { cachejobs::MAX_PARALLEL };
                // Check on what is running.
                let ids: Vec<u64> = running.keys().copied().collect();
                for id in ids {
                    let state = queue().lock().ok().and_then(|q| q.get(id).map(|j| j.state.clone()));
                    let Some(r) = running.get_mut(&id) else { continue };
                    if !matches!(state, Some(State::Running)) {
                        // Paused or cancelled (or removed): stop the fetch.
                        r.halt();
                        running.remove(&id);
                        continue;
                    }
                    let size = r.size();
                    let speed = size.saturating_sub(r.last_size) / 2;
                    r.last_size = size;
                    let is_timed = queue().lock().ok().and_then(|q| q.get(id).and_then(|j| j.duration_secs)).is_some();
                    match r.finished(is_timed) {
                        Some((ok_run, why)) => {
                            let stem = r.stem.clone();
                            running.remove(&id);
                            let file = biggest_file(&stem).filter(|f| f.metadata().map(|m| m.len() > 10_000).unwrap_or(false));
                            let ok = file.is_some() && ok_run;
                            edit(|q| match (&file, ok) {
                                (Some(f), true) => {
                                    let n = f.metadata().map(|m| m.len()).unwrap_or(size);
                                    q.progress(id, n, Some(n), 0);
                                    q.finish(id, &f.to_string_lossy(), now());
                                }
                                _ => q.fail(id, if !why.is_empty() { &why } else if ok_run { "nothing was recorded" } else { "the download ended early" }, now()),
                            });
                            evict();
                        }
                        None => edit(|q| q.progress(id, size, None, speed)),
                    }
                }
                // Start what may start.
                edit(|q| q.expire_missed(now()));
                let todo = queue().lock().map(|q| q.runnable(parallel, now())).unwrap_or_default();
                for id in todo {
                    let Some(mut job) = queue().lock().ok().and_then(|q| q.get(id).cloned()) else { continue };
                    // A scheduled recording lasts until its programme ends.
                    if let Some(end) = job.end_at {
                        job.duration_secs = Some((end - now()).max(1) as u64);
                    }
                    let _ = std::fs::create_dir_all(cache_dir());
                    let stem = cache_dir().join(format!("{id}-{}", safe_name(&job.title)));
                    if is_hls(&job) {
                        let (stop, bytes, done) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)), Arc::new(Mutex::new(None)));
                        let (url, out) = (job.source.clone(), stem.with_extension("ts"));
                        let until = job.duration_secs.map(|s| now() + s as i64);
                        let (s2, b2, d2) = (stop.clone(), bytes.clone(), done.clone());
                        std::thread::spawn(move || {
                            let r = mde_media_core::hlsrec::record(&url, &out, until, 1080, &s2, &b2).map_err(|e| format!("{e:#}"));
                            if let Ok(mut d) = d2.lock() {
                                *d = Some(r);
                            }
                        });
                        edit(|q| q.start(id));
                        running.insert(id, Running { work: Work::Hls { stop, bytes, done }, stem, last_size: 0 });
                        continue;
                    }
                    let (mut cmd, _path) = command_for(&job, &stem, playing);
                    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
                    match cmd.spawn() {
                        Ok(child) => {
                            edit(|q| q.start(id));
                            running.insert(id, Running { work: Work::Proc(child), stem, last_size: 0 });
                        }
                        Err(e) => edit(|q| q.fail(id, &format!("could not start: {e}"), now())),
                    }
                }
            }
        })
        .ok();
}

/// What a row on Settings > Caching does when OK is pressed; returns the sentence to show.
pub fn settings_action(what: &str) -> String {
    let jobs = snapshot();
    match what {
        "pause_all" => {
            let waiting = jobs.iter().any(|j| matches!(j.state, State::Running | State::Queued));
            edit(|q| q.pause_all(waiting));
            if waiting { "Caching paused".into() } else { "Caching resumed".into() }
        }
        "retry_failed" => {
            let ids: Vec<u64> = jobs.iter().filter(|j| matches!(j.state, State::Failed(_))).map(|j| j.id).collect();
            edit(|q| ids.iter().for_each(|id| q.retry(*id)));
            format!("Trying {} again", ids.len())
        }
        "clear_finished" => {
            let finished: Vec<&Job> = jobs.iter().filter(|j| j.state.finished()).collect();
            for j in &finished {
                if let Some(p) = &j.path {
                    let _ = std::fs::remove_file(p);
                }
            }
            let ids: Vec<u64> = finished.iter().map(|j| j.id).collect();
            edit(|q| ids.iter().for_each(|id| q.remove(*id)));
            format!("Cleared {} items", ids.len())
        }
        other => match other.strip_prefix("job.").and_then(|n| n.parse::<u64>().ok()).and_then(|id| jobs.iter().find(|j| j.id == id)) {
            Some(j) => {
                let id = j.id;
                match j.state {
                    State::Running | State::Queued => {
                        edit(|q| q.pause(id));
                        "Paused".into()
                    }
                    State::Paused => {
                        edit(|q| q.resume(id));
                        "Resumed".into()
                    }
                    State::Failed(_) => {
                        edit(|q| q.retry(id));
                        "Trying again".into()
                    }
                    State::Done => {
                        let keep = !j.keep;
                        edit(|q| q.set_keep(id, keep));
                        if keep { "Kept: it will not be deleted to make room".into() } else { "No longer kept".into() }
                    }
                    State::Cancelled => String::new(),
                }
            }
            None => String::new(),
        },
    }
}

/// Delete the oldest things when the cache is over its share of the disk.
fn evict() {
    let Some((total, _)) = cachejobs::disk_space(&cache_dir().parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))) else { return };
    let budget = total / 100 * fill_pct();
    let plan = queue().lock().map(|q| cachejobs::eviction_plan(&q, budget)).unwrap_or_default();
    for id in plan {
        if let Some(path) = queue().lock().ok().and_then(|q| q.get(id).and_then(|j| j.path.clone())) {
            let _ = std::fs::remove_file(path);
        }
        edit(|q| q.remove(id));
    }
}

/// Free space on the disk and what the cache itself holds, for the widget: `(total, free, cached)` in bytes.
pub fn disk_figures() -> Option<(u64, u64, u64)> {
    let dir = cache_dir();
    let probe = if dir.exists() { dir } else { dir.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/")) };
    let (total, free) = cachejobs::disk_space(&probe)?;
    let cached = queue().lock().map(|q| q.cached_bytes()).unwrap_or(0);
    Some((total, free, cached))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_safe_and_short() {
        assert_eq!(safe_name("Film: The \"Best\" / 2024!"), "Film__The__Best____2024");
        assert!(safe_name(&"x".repeat(200)).len() <= 60);
    }

    #[test]
    fn a_stream_is_recorded_in_process_and_a_video_asks_for_english() {
        let mut q = Queue::default();
        let id = q.add_timed(Kind::Live, "News", "https://x/live/playlist.m3u8", Some("c"), 1800, 0);
        assert!(is_hls(q.get(id).unwrap()));
        let yid = q.add(Kind::Youtube, "V", "https://youtu.be/x", None, 0);
        let (cmd, _) = command_for(q.get(yid).unwrap(), std::path::Path::new("/c/2-V"), true);
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into()).collect();
        assert!(args.windows(2).any(|w| w[0] == "--extractor-args" && w[1] == "youtube:lang=en"), "{args:?}");
        assert!(args.contains(&"--limit-rate".to_string()), "rate-limited while something plays");
    }
}
