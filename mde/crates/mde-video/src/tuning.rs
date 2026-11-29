//! Server tuning: audit a Jellyfin server's transcoding configuration against what this
//! client needs, recommend changes, and (only when the user confirms) apply them.
//!
//! Safety rules, all enforced here and tested:
//! * Auditing is read-only.
//! * Applying needs an administrator account, writes a backup of the full original settings
//!   first, changes only the keys that were selected, and reads the settings back to verify.
//! * `revert` restores the backup exactly.
//! * Hardware acceleration is never switched on without the user saying what GPU the *server* has
//!   (the client cannot see it), because a wrong choice breaks every transcode.

use anyhow::{bail, Context, Result};
use mde_media_core::jellyfin::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The encoding configuration endpoint.
const ENCODING: &str = "/System/Configuration/encoding";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Clearly better for this client; safe.
    Recommended,
    /// A nice-to-have.
    Optional,
    /// Cannot be decided from here: needs the user to say something about the server.
    NeedsInput,
}

/// Something the user can tell us that the client cannot discover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServerGpu {
    #[default]
    Unknown,
    /// No usable GPU: stay on software.
    None,
    /// Intel or AMD through VA-API (/dev/dri/renderD*).
    Vaapi,
    /// Intel Quick Sync (needs the Intel media driver on the server).
    Qsv,
    /// NVIDIA NVENC/NVDEC.
    Nvenc,
}

impl ServerGpu {
    fn acceleration_type(self) -> Option<&'static str> {
        match self {
            ServerGpu::Vaapi => Some("vaapi"),
            ServerGpu::Qsv => Some("qsv"),
            ServerGpu::Nvenc => Some("nvenc"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub key: String,
    pub from: Value,
    pub to: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recommendation {
    pub id: &'static str,
    pub title: String,
    pub why: String,
    pub severity: Severity,
    pub changes: Vec<Change>,
}

/// What the audit read from the server.
#[derive(Debug, Clone)]
pub struct ServerState {
    pub version: String,
    pub is_admin: bool,
    /// The full `EncodingOptions` object, exactly as the server returned it.
    pub encoding: Value,
    pub policy: Value,
}

/// Read-only: three GETs.
pub fn audit(client: &Client) -> Result<ServerState> {
    let me = client.get(&format!("/Users/{}", client.user_id())).context("reading the signed-in user")?;
    let info = client.get("/System/Info").context("reading server info")?;
    let is_admin = me["Policy"]["IsAdministrator"].as_bool().unwrap_or(false);
    // Non-admins cannot read the encoding config; report that instead of failing the audit.
    let encoding = if is_admin { client.get(ENCODING).context("reading the transcoding settings")? } else { Value::Null };
    Ok(ServerState { version: info["Version"].as_str().unwrap_or("").to_string(), is_admin, encoding, policy: me["Policy"].clone() })
}

fn change(enc: &Value, key: &str, to: Value) -> Option<Change> {
    let from = enc.get(key).cloned().unwrap_or(Value::Null);
    (from != to).then(|| Change { key: key.to_string(), from, to })
}

fn changes(enc: &Value, pairs: &[(&str, Value)]) -> Vec<Change> {
    pairs.iter().filter_map(|(k, v)| change(enc, k, v.clone())).collect()
}

/// Hardware decode list for a given acceleration type. Everything the client can ask for.
fn hw_decoding_codecs(kind: &str) -> Value {
    match kind {
        // Kaby Lake and newer decode all of these; unsupported ones are skipped by the server.
        "vaapi" | "qsv" => json!(["h264", "hevc", "mpeg2video", "vc1", "vp8", "vp9"]),
        "nvenc" => json!(["h264", "hevc", "mpeg2video", "vc1", "vp8", "vp9", "av1"]),
        _ => json!(["h264", "vc1"]),
    }
}

/// Pure: what should change on this server for this client?
///
/// This client always shows SDR (the player has no HDR output), so it needs the server to tone-map
/// HDR sources. `gpu` is what the user told us about the *server's* hardware.
pub fn recommend(state: &ServerState, gpu: ServerGpu) -> Vec<Recommendation> {
    let enc = &state.encoding;
    let mut out = Vec::new();
    if !state.is_admin || enc.is_null() {
        return out;
    }
    let hw = enc["HardwareAccelerationType"].as_str().unwrap_or("none");
    let accelerated = hw != "none" && !hw.is_empty();

    // 1. Tone-mapping. Without it HDR / Dolby Vision transcodes look flat and grey.
    let mut tm = vec![("EnableTonemapping", json!(true)), ("TonemappingAlgorithm", json!("bt2390"))];
    // Intel hardware tone-mapping is much cheaper than the software path.
    if matches!(hw, "vaapi" | "qsv") {
        tm.push(("EnableVppTonemapping", json!(true)));
    }
    let tm_changes = changes(enc, &tm);
    if !tm_changes.is_empty() {
        out.push(Recommendation {
            id: "tonemapping",
            title: "Tone-map HDR to SDR".into(),
            why: "This player shows SDR, so the server must convert HDR and Dolby Vision. With tone-mapping off those transcodes look flat and grey. BT.2390 is the highest-quality algorithm.".into(),
            severity: Severity::Recommended,
            changes: tm_changes,
        });
    }

    // 2. Throttling + segment deletion: less CPU, no temp-file build-up.
    let th = changes(enc, &[("EnableThrottling", json!(true)), ("EnableSegmentDeletion", json!(true))]);
    if !th.is_empty() {
        out.push(Recommendation {
            id: "throttling",
            title: "Throttle transcodes and clean up segments".into(),
            why: "Throttling stops ffmpeg racing far ahead of the viewer (saves CPU), and segment deletion removes old transcode files instead of letting them pile up on the server's disk.".into(),
            severity: Severity::Recommended,
            changes: th,
        });
    }

    // 3. Hardware acceleration: only with the user's say-so.
    match (accelerated, gpu.acceleration_type()) {
        (false, Some(kind)) => {
            let mut pairs = vec![
                ("HardwareAccelerationType", json!(kind)),
                ("EnableHardwareEncoding", json!(true)),
                ("HardwareDecodingCodecs", hw_decoding_codecs(kind)),
                ("EnableDecodingColorDepth10Hevc", json!(true)),
                ("EnableDecodingColorDepth10Vp9", json!(true)),
            ];
            if matches!(kind, "vaapi") && enc["VaapiDevice"].as_str().unwrap_or("").is_empty() {
                pairs.push(("VaapiDevice", json!("/dev/dri/renderD128")));
            }
            out.push(Recommendation {
                id: "hardware",
                title: format!("Turn on {} hardware acceleration", kind.to_uppercase()),
                why: "Transcoding is on the CPU right now. A GPU does the same work with far less load and heat. This only works if the server really has that hardware and its drivers: if transcodes fail afterwards, use Undo.".into(),
                severity: Severity::Recommended,
                changes: changes(enc, &pairs),
            });
        }
        (false, None) if gpu == ServerGpu::Unknown => out.push(Recommendation {
            id: "hardware",
            title: "Hardware acceleration is off".into(),
            why: "Transcoding runs on the CPU. If the server has an Intel/AMD GPU (VA-API), Intel Quick Sync, or an NVIDIA card, say which and this can be switched on. I cannot see the server's hardware from here.".into(),
            severity: Severity::NeedsInput,
            changes: vec![],
        }),
        _ => {}
    }

    // 4. Server-side stereo downmix quality (transcodes of 5.1 audio).
    let dm = changes(enc, &[("DownMixStereoAlgorithm", json!("Dave750"))]);
    if enc["DownMixStereoAlgorithm"].as_str().unwrap_or("None") == "None" && !dm.is_empty() {
        out.push(Recommendation {
            id: "downmix",
            title: "Better 5.1 → stereo downmix in transcodes".into(),
            why: "Uses a proper downmix matrix (Dave750) so dialogue stays clear when the server transcodes surround audio.".into(),
            severity: Severity::Optional,
            changes: dm,
        });
    }

    // 5. User policy that would silently force or block transcoding.
    let mut blocked = Vec::new();
    for (k, label) in [("EnableVideoPlaybackTranscoding", "video transcoding"), ("EnablePlaybackRemuxing", "remuxing (direct stream)")] {
        if state.policy[k].as_bool() == Some(false) {
            blocked.push(label);
        }
    }
    if !blocked.is_empty() {
        out.push(Recommendation {
            id: "policy",
            title: "This user cannot use transcoding or remuxing".into(),
            why: format!("The account has {} switched off, so HDR and unsupported files will not play. Enable it for this user in the Jellyfin dashboard (this tool does not edit user policies).", blocked.join(" and ")),
            severity: Severity::NeedsInput,
            changes: vec![],
        });
    }
    let limit = state.policy["RemoteClientBitrateLimit"].as_i64().unwrap_or(0);
    if limit > 0 && limit < 8_000_000 {
        out.push(Recommendation {
            id: "bitrate",
            title: "A low bitrate limit is set for this user".into(),
            why: format!("The account is capped at {:.1} Mbps, which forces low-quality transcodes. Raise or clear it in the Jellyfin dashboard.", limit as f64 / 1e6),
            severity: Severity::NeedsInput,
            changes: vec![],
        });
    }
    out
}

// ------------------------------------------------------------------ apply ---

/// Merge `selected` changes into the original encoding object. Only the named keys change.
pub fn merged(original: &Value, selected: &[&Recommendation]) -> Value {
    let mut new = original.clone();
    for r in selected {
        for c in &r.changes {
            new[&c.key] = c.to.clone();
        }
    }
    new
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Backup {
    pub server: String,
    pub created_unix: i64,
    pub server_version: String,
    /// The complete original `EncodingOptions`.
    pub encoding: Value,
    pub applied: Vec<String>,
}

pub fn backup_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("server-backups")
}

/// Write a backup (0600) before touching anything. Returns its path.
pub fn write_backup(dir: &Path, server: &str, state: &ServerState, applied: &[&str], now: i64) -> Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::create_dir_all(dir)?;
    let name = format!("{}-{now}.json", server.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
    let path = dir.join(name);
    let b = Backup { server: server.to_string(), created_unix: now, server_version: state.version.clone(), encoding: state.encoding.clone(), applied: applied.iter().map(|s| s.to_string()).collect() };
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).with_context(|| format!("creating backup {}", path.display()))?;
    f.write_all(serde_json::to_string_pretty(&b)?.as_bytes())?;
    f.sync_all()?;
    Ok(path)
}

/// Newest backup for a server, if any.
pub fn latest_backup(dir: &Path, server: &str) -> Option<PathBuf> {
    let prefix = format!("{}-", server.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".json"))).collect();
    v.sort();
    v.pop()
}

#[derive(Debug)]
pub struct Applied {
    pub backup: PathBuf,
    pub changed_keys: Vec<String>,
    /// Keys whose value did not stick when read back (the server rejected or rewrote them).
    pub not_applied: Vec<String>,
}

/// Apply the selected recommendations. Order: check → backup → write → verify.
pub fn apply(client: &Client, server_id: &str, state: &ServerState, selected: &[&Recommendation], backup_dir: &Path, now: i64) -> Result<Applied> {
    if !state.is_admin {
        bail!("this account is not a Jellyfin administrator, so it cannot change server settings");
    }
    let selected: Vec<&Recommendation> = selected.iter().copied().filter(|r| !r.changes.is_empty()).collect();
    if selected.is_empty() {
        bail!("nothing selected to apply");
    }
    let ids: Vec<&str> = selected.iter().map(|r| r.id).collect();
    // 1. Backup first. If this fails, nothing is changed.
    let backup = write_backup(backup_dir, server_id, state, &ids, now)?;
    // 2. Write the full object with only the selected keys changed.
    let new = merged(&state.encoding, &selected);
    client.post_json(ENCODING, new.clone()).context("the server refused the new settings (nothing was changed)")?;
    // 3. Read back and verify.
    let after = client.get(ENCODING).context("re-reading the settings to verify")?;
    let mut changed = Vec::new();
    let mut missed = Vec::new();
    for r in &selected {
        for c in &r.changes {
            if after[&c.key] == c.to {
                changed.push(c.key.clone());
            } else {
                missed.push(c.key.clone());
            }
        }
    }
    Ok(Applied { backup, changed_keys: changed, not_applied: missed })
}

/// Put the server's encoding settings back exactly as the backup recorded them.
pub fn revert(client: &Client, backup_path: &Path) -> Result<()> {
    let b: Backup = serde_json::from_str(&std::fs::read_to_string(backup_path).context("reading the backup")?).context("the backup file is damaged")?;
    if b.encoding.is_null() || !b.encoding.is_object() {
        bail!("the backup holds no settings");
    }
    client.post_json(ENCODING, b.encoding.clone()).context("the server refused the restore")?;
    let after = client.get(ENCODING)?;
    if after != b.encoding {
        // Some servers normalise on save, so report exactly which keys differ.
        let mismatched: Vec<&String> = b.encoding.as_object().unwrap().keys().filter(|k| after[k.as_str()] != b.encoding[k.as_str()]).collect();
        if !mismatched.is_empty() {
            bail!("restored, but these settings differ from the backup: {}", mismatched.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", "));
        }
    }
    Ok(())
}

/// One line per change, for the dialog and logs.
pub fn describe(c: &Change) -> String {
    let show = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => "unset".into(),
        other => other.to_string(),
    };
    format!("{}: {} → {}", c.key, show(&c.from), show(&c.to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mde_media_core::jellyfin::{ClientInfo, Error, Http, Request, Response};
    use std::sync::{Arc, Mutex};

    /// The settings the user's server actually had when this feature was written.
    fn real_world_encoding() -> Value {
        json!({
            "EncodingThreadCount": -1, "EnableThrottling": false, "EnableSegmentDeletion": false, "HardwareAccelerationType": "none",
            "VaapiDevice": "/dev/dri/renderD128", "EnableTonemapping": false, "EnableVppTonemapping": false, "TonemappingAlgorithm": "bt2390",
            "DownMixStereoAlgorithm": "None", "EnableHardwareEncoding": true, "HardwareDecodingCodecs": ["h264", "vc1"],
            "EnableDecodingColorDepth10Hevc": true, "EnableDecodingColorDepth10Vp9": true, "H264Crf": 23, "AllowHevcEncoding": false,
        })
    }

    fn state(enc: Value, admin: bool) -> ServerState {
        ServerState { version: "10.10.5".into(), is_admin: admin, encoding: enc, policy: json!({"IsAdministrator": admin, "EnableVideoPlaybackTranscoding": true, "EnablePlaybackRemuxing": true, "RemoteClientBitrateLimit": 0}) }
    }

    fn ids(r: &[Recommendation]) -> Vec<&'static str> {
        r.iter().map(|x| x.id).collect()
    }

    #[test]
    fn the_real_server_gets_tonemapping_and_throttling_an_and_nothing_to_recommend_on_an_already_tuned_server() {
        // Merged from `the_real_server_gets_tonemapping_and_throttling_and_asks_about_the_gpu` and `nothing_to_recommend_on_an_already_tuned_server`; each runs in its own closure.
        (|| {
        let r = recommend(&state(real_world_encoding(), true), ServerGpu::Unknown);
        assert_eq!(ids(&r), vec!["tonemapping", "throttling", "hardware", "downmix"]);
        let tm = &r[0];
        assert_eq!(tm.changes.len(), 1, "the algorithm is already bt2390, so only the switch changes");
        assert_eq!(tm.changes[0], Change { key: "EnableTonemapping".into(), from: json!(false), to: json!(true) });
        assert_eq!(r[2].severity, Severity::NeedsInput);
        assert!(r[2].changes.is_empty(), "never guesses the GPU");
    })();
        (|| {
        let mut e = real_world_encoding();
        for (k, v) in [("EnableTonemapping", json!(true)), ("EnableThrottling", json!(true)), ("EnableSegmentDeletion", json!(true)), ("DownMixStereoAlgorithm", json!("Dave750")), ("HardwareAccelerationType", json!("vaapi"))] {
            e[k] = v;
        }
        e["EnableVppTonemapping"] = json!(true);
        assert!(recommend(&state(e, true), ServerGpu::Vaapi).is_empty());
    })();
    }

    #[test]
    fn hardware_is_only_enabled_when_the_user_names_the_gpu_and_intel_hardware_adds_vpp_tonemapping() {
        // Merged from `hardware_is_only_enabled_when_the_user_names_the_gpu` and `intel_hardware_adds_vpp_tonemapping`; each runs in its own closure.
        (|| {
        let r = recommend(&state(real_world_encoding(), true), ServerGpu::Vaapi);
        let hw = r.iter().find(|x| x.id == "hardware").unwrap();
        assert_eq!(hw.severity, Severity::Recommended);
        let keys: Vec<&str> = hw.changes.iter().map(|c| c.key.as_str()).collect();
        assert!(keys.contains(&"HardwareAccelerationType") && keys.contains(&"HardwareDecodingCodecs"));
        assert!(!keys.contains(&"VaapiDevice"), "a device path is already set, so it is left alone");
        let ty = hw.changes.iter().find(|c| c.key == "HardwareAccelerationType").unwrap();
        assert_eq!(ty.to, json!("vaapi"));
        let none = recommend(&state(real_world_encoding(), true), ServerGpu::None);
        assert!(none.iter().all(|x| x.id != "hardware"), "user said no GPU: stay on software, say nothing more");
    })();
        (|| {
        let mut e = real_world_encoding();
        e["HardwareAccelerationType"] = json!("vaapi");
        let r = recommend(&state(e, true), ServerGpu::Unknown);
        let tm = r.iter().find(|x| x.id == "tonemapping").unwrap();
        assert!(tm.changes.iter().any(|c| c.key == "EnableVppTonemapping"));
    })();
    }

    #[test]
    fn non_admins_get_no_recommendations_and_cannot_apply_and_policy_problems_are_reported_but_never_edited() {
        // Merged from `non_admins_get_no_recommendations_and_cannot_apply` and `policy_problems_are_reported_but_never_edited`; each runs in its own closure.
        (|| {
        assert!(recommend(&state(Value::Null, false), ServerGpu::Unknown).is_empty());
        let s = state(real_world_encoding(), false);
        let rec = Recommendation { id: "x", title: String::new(), why: String::new(), severity: Severity::Recommended, changes: vec![Change { key: "EnableThrottling".into(), from: json!(false), to: json!(true) }] };
        let rec_ref = [&rec];
        let client = Client::with_http("http://h", ClientInfo::new("T", "d"), Arc::new(Rec::new(vec![]))).with_session("t", "u");
        let err = apply(&client, "srv", &s, &rec_ref, std::env::temp_dir().as_path(), 1).unwrap_err();
        assert!(format!("{err}").contains("not a Jellyfin administrator"));
    })();
        (|| {
        let mut s = state(real_world_encoding(), true);
        s.policy["EnableVideoPlaybackTranscoding"] = json!(false);
        s.policy["RemoteClientBitrateLimit"] = json!(2_000_000);
        let r = recommend(&s, ServerGpu::None);
        let p = r.iter().find(|x| x.id == "policy").unwrap();
        assert_eq!((p.severity, p.changes.len()), (Severity::NeedsInput, 0));
        assert!(r.iter().find(|x| x.id == "bitrate").unwrap().why.contains("2.0 Mbps"));
    })();
    }

    #[test]
    fn merge_changes_only_the_selected_keys_and_describe_reads_well() {
        // Merged from `merge_changes_only_the_selected_keys` and `describe_reads_well`; each runs in its own closure.
        (|| {
        let orig = real_world_encoding();
        let r = recommend(&state(orig.clone(), true), ServerGpu::Unknown);
        let only_tm = [&r[0]];
        let m = merged(&orig, &only_tm);
        assert_eq!(m["EnableTonemapping"], json!(true));
        assert_eq!(m["EnableThrottling"], json!(false), "unselected recommendation untouched");
        let mut expect = orig.clone();
        expect["EnableTonemapping"] = json!(true);
        assert_eq!(m, expect, "every other key is byte-for-byte the original");
        assert_eq!(merged(&orig, &[]), orig);
    })();
        (|| {
        assert_eq!(describe(&Change { key: "EnableTonemapping".into(), from: json!(false), to: json!(true) }), "EnableTonemapping: false → true");
        assert_eq!(describe(&Change { key: "VaapiDevice".into(), from: Value::Null, to: json!("/dev/dri/renderD128") }), "VaapiDevice: unset → /dev/dri/renderD128");
    })();
    }

    // ---- apply / revert against a stateful fake server ----

    struct Rec {
        /// The server's current encoding config; POSTs replace it.
        enc: Mutex<Value>,
        log: Mutex<Vec<String>>,
        reject_posts: bool,
        /// Keys the fake server silently refuses to change.
        sticky: Vec<&'static str>,
    }
    impl Rec {
        fn new(_: Vec<()>) -> Self {
            Rec { enc: Mutex::new(real_world_encoding()), log: Mutex::new(vec![]), reject_posts: false, sticky: vec![] }
        }
    }
    impl Http for Rec {
        fn send(&self, r: &Request) -> std::result::Result<Response, Error> {
            self.log.lock().unwrap().push(format!("{} {}", r.method, r.url));
            let json = |v: &Value| Ok(Response { status: 200, content_type: "application/json".into(), body: v.to_string().into_bytes() });
            if r.url.ends_with("/System/Configuration/encoding") {
                if r.method == "POST" {
                    if self.reject_posts {
                        return Ok(Response { status: 500, content_type: String::new(), body: vec![] });
                    }
                    let mut new = r.body.clone().unwrap();
                    let cur = self.enc.lock().unwrap().clone();
                    for k in &self.sticky {
                        new[*k] = cur[*k].clone();
                    }
                    *self.enc.lock().unwrap() = new;
                    return Ok(Response { status: 204, content_type: String::new(), body: vec![] });
                }
                return json(&self.enc.lock().unwrap().clone());
            }
            json(&json!({}))
        }
    }

    fn fake(rec: Rec) -> (Client, Arc<Rec>) {
        let rec = Arc::new(rec);
        (Client::with_http("http://h", ClientInfo::new("T", "d"), rec.clone()).with_session("t", "u"), rec)
    }

    #[test]
    fn apply_backs_up_first_writes_only_selected_keys_and_verifies_and_revert_restores_the_original_exactly() {
        // Merged from `apply_backs_up_first_writes_only_selected_keys_and_verifies` and `revert_restores_the_original_exactly`; each runs in its own closure.
        (|| {
        let (client, rec) = fake(Rec::new(vec![]));
        let dir = tempfile::tempdir().unwrap();
        let s = state(real_world_encoding(), true);
        let recs = recommend(&s, ServerGpu::Unknown);
        let sel = [&recs[0], &recs[1]];
        let done = apply(&client, "172.20.0.2", &s, &sel, dir.path(), 1000).unwrap();
        assert!(done.not_applied.is_empty(), "{:?}", done.not_applied);
        assert!(done.changed_keys.contains(&"EnableTonemapping".to_string()) && done.changed_keys.contains(&"EnableThrottling".to_string()));
        let now = rec.enc.lock().unwrap().clone();
        assert_eq!((now["EnableTonemapping"].clone(), now["EnableThrottling"].clone(), now["EnableSegmentDeletion"].clone()), (json!(true), json!(true), json!(true)));
        assert_eq!(now["HardwareAccelerationType"], json!("none"), "unselected change left alone");
        // The backup holds the ORIGINAL, is private, and was written before the POST.
        let b: Backup = serde_json::from_str(&std::fs::read_to_string(&done.backup).unwrap()).unwrap();
        assert_eq!(b.encoding, real_world_encoding());
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&done.backup).unwrap().permissions()) & 0o777, 0o600);
        let log = rec.log.lock().unwrap();
        assert_eq!(log.iter().filter(|l| l.starts_with("POST")).count(), 1, "exactly one write");
    })();
        (|| {
        let (client, rec) = fake(Rec::new(vec![]));
        let dir = tempfile::tempdir().unwrap();
        let s = state(real_world_encoding(), true);
        let recs = recommend(&s, ServerGpu::Vaapi);
        let all: Vec<&Recommendation> = recs.iter().filter(|r| !r.changes.is_empty()).collect();
        let done = apply(&client, "srv", &s, &all, dir.path(), 5).unwrap();
        assert_ne!(*rec.enc.lock().unwrap(), real_world_encoding());
        revert(&client, &done.backup).unwrap();
        assert_eq!(*rec.enc.lock().unwrap(), real_world_encoding(), "back to exactly what it was");
        assert_eq!(latest_backup(dir.path(), "srv").unwrap(), done.backup);
    })();
    }

    #[test]
    fn a_refusing_server_is_left_untouched_and_reported_and_settings_the_server_silently_ignores_are_reported_() {
        // Merged from `a_refusing_server_is_left_untouched_and_reported` and `settings_the_server_silently_ignores_are_reported_not_claimed`; each runs in its own closure.
        (|| {
        let (client, rec) = fake(Rec { reject_posts: true, ..Rec::new(vec![]) });
        let dir = tempfile::tempdir().unwrap();
        let s = state(real_world_encoding(), true);
        let recs = recommend(&s, ServerGpu::Unknown);
        let err = apply(&client, "srv", &s, &[&recs[0]], dir.path(), 1).unwrap_err();
        assert!(format!("{err:#}").contains("nothing was changed"), "{err:#}");
        assert_eq!(*rec.enc.lock().unwrap(), real_world_encoding());
    })();
        (|| {
        let (client, _rec) = fake(Rec { sticky: vec!["EnableTonemapping"], ..Rec::new(vec![]) });
        let dir = tempfile::tempdir().unwrap();
        let s = state(real_world_encoding(), true);
        let recs = recommend(&s, ServerGpu::Unknown);
        let done = apply(&client, "srv", &s, &[&recs[0]], dir.path(), 1).unwrap();
        assert_eq!(done.not_applied, vec!["EnableTonemapping"]);
        assert!(done.changed_keys.is_empty());
    })();
    }

    #[test]
    fn nothing_selected_and_damaged_backups_are_errors_and_backups_do_not_overwrite_each_other_and_latest_is_newest() {
        // Merged from `nothing_selected_and_damaged_backups_are_errors` and `backups_do_not_overwrite_each_other_and_latest_is_newest`; each runs in its own closure.
        (|| {
        let (client, _) = fake(Rec::new(vec![]));
        let dir = tempfile::tempdir().unwrap();
        let s = state(real_world_encoding(), true);
        assert!(apply(&client, "srv", &s, &[], dir.path(), 1).is_err());
        let empty = Recommendation { id: "e", title: String::new(), why: String::new(), severity: Severity::NeedsInput, changes: vec![] };
        assert!(apply(&client, "srv", &s, &[&empty], dir.path(), 1).is_err(), "advice-only items cannot be applied");
        let bad = dir.path().join("bad.json");
        std::fs::write(&bad, "not json").unwrap();
        assert!(revert(&client, &bad).is_err());
        std::fs::write(&bad, r#"{"server":"s","created_unix":1,"server_version":"","encoding":null,"applied":[]}"#).unwrap();
        assert!(revert(&client, &bad).is_err(), "a backup with no settings is refused");
    })();
        (|| {
        let dir = tempfile::tempdir().unwrap();
        let s = state(real_world_encoding(), true);
        let a = write_backup(dir.path(), "172.20.0.2", &s, &["x"], 100).unwrap();
        let b = write_backup(dir.path(), "172.20.0.2", &s, &["y"], 200).unwrap();
        assert_ne!(a, b);
        assert!(write_backup(dir.path(), "172.20.0.2", &s, &["y"], 200).is_err(), "never clobbers an existing backup");
        assert_eq!(latest_backup(dir.path(), "172.20.0.2").unwrap(), b);
        assert!(latest_backup(dir.path(), "other").is_none());
    })();
    }
}
