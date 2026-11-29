//! W714: sign in once, then reuse the saved token. Tokens live in a 0600 file under the
//! app's data dir, never in settings or logs.

use crate::backend::JellyfinVideo;
use crate::places::{read_credential, Candidate};
use anyhow::{bail, Result};
use mde_media_core::jellyfin::{Client, ClientInfo, Error};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub token: String,
    pub user_id: String,
    pub user: String,
}

/// One file per (server, user).
pub struct SessionStore {
    dir: PathBuf,
}

impl SessionStore {
    pub fn new() -> Self {
        Self::at(dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("neighbourhood-video").join("sessions"))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path(&self, base: &str, user: &str) -> PathBuf {
        let h = Sha256::digest(format!("{}|{}", base.trim_end_matches('/').to_lowercase(), user).as_bytes());
        self.dir.join(format!("{}.json", &hex::encode(h)[..24]))
    }

    pub fn load(&self, base: &str, user: &str) -> Option<Saved> {
        serde_json::from_str(&std::fs::read_to_string(self.path(base, user)).ok()?).ok()
    }

    pub fn save(&self, base: &str, s: &Saved) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::create_dir_all(&self.dir)?;
        let p = self.path(base, &s.user);
        let tmp = p.with_extension("tmp");
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(serde_json::to_string(s)?.as_bytes())?;
        std::fs::rename(tmp, p)?;
        Ok(())
    }

    pub fn forget(&self, base: &str, user: &str) {
        let _ = std::fs::remove_file(self.path(base, user));
    }
}

impl Default for SessionStore {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Connect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Connect::Ready(_) => write!(f, "Ready"),
            Connect::NeedPassword => write!(f, "NeedPassword"),
        }
    }
}

pub fn client_info() -> ClientInfo {
    let host = hostname::get().unwrap_or_default().to_string_lossy().to_string();
    ClientInfo::new("NeighbourhoodVideo", &format!("mde-video-{host}"))
}

pub enum Connect {
    Ready(JellyfinVideo),
    /// A password is needed (nothing saved, nothing readable).
    NeedPassword,
}

/// Connect to a server. Order: saved token → provided/stored password → ask.
/// A rejected saved token is forgotten and falls through to the password.
pub fn connect(c: &Candidate, password: Option<&str>, store: &SessionStore) -> Result<Connect> {
    let new_client = || Client::new(&c.base_url, client_info()).timeout(Duration::from_secs(30));

    if let Some(s) = store.load(&c.base_url, &c.username) {
        let client = new_client().with_session(&s.token, &s.user_id);
        match client.validate_session() {
            Ok(()) => return Ok(Connect::Ready(JellyfinVideo::new(&c.id, client))),
            Err(e) if matches!(e.downcast_ref::<Error>(), Some(Error::Unauthorized)) => store.forget(&c.base_url, &c.username),
            // Unreachable etc.: do not forget a possibly-good token, surface the problem.
            Err(e) => return Err(e),
        }
    }
    let pw = match password.map(str::to_string).or_else(|| read_credential(c)) {
        Some(p) => p,
        None => return Ok(Connect::NeedPassword),
    };
    if c.username.is_empty() {
        bail!("this server needs a user name");
    }
    let mut client = new_client();
    let auth = client.authenticate_by_name(&c.username, &pw)?;
    store.save(&c.base_url, &Saved { token: auth.token, user_id: auth.user_id, user: c.username.clone() })?;
    Ok(Connect::Ready(JellyfinVideo::new(&c.id, client)))
}

/// Sign out: revoke on the server (best effort) and forget locally.
pub fn sign_out(be: &JellyfinVideo, c: &Candidate, store: &SessionStore) {
    let mut client = be.client().clone();
    let _ = client.logout();
    store.forget(&c.base_url, &c.username);
}

#[allow(dead_code)]
fn _assert_path(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn tokens_are_stored_per_server_and_user_with_private_and_corrupt_session_file_is_treated_as_signed_out() {
        // Merged from `tokens_are_stored_per_server_and_user_with_private_permissions` and `corrupt_session_file_is_treated_as_signed_out`; each runs in its own closure.
        (|| {
        let d = tempfile::tempdir().unwrap();
        let st = SessionStore::at(d.path().to_path_buf());
        let s = Saved { token: "T".into(), user_id: "U".into(), user: "bob".into() };
        assert!(st.load("http://h:8096", "bob").is_none());
        st.save("http://h:8096/", &s).unwrap();
        assert_eq!(st.load("http://h:8096", "bob"), Some(s.clone()), "trailing slash and case do not matter");
        assert_eq!(st.load("HTTP://H:8096", "bob"), Some(s.clone()));
        assert!(st.load("http://h:8096", "alice").is_none(), "other user");
        assert!(st.load("http://other:8096", "bob").is_none(), "other server");
        let f = std::fs::read_dir(d.path()).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!f.file_name().unwrap().to_string_lossy().contains("bob"), "no user name in the filename");
        st.forget("http://h:8096", "bob");
        assert!(st.load("http://h:8096", "bob").is_none());
    })();
        (|| {
        let d = tempfile::tempdir().unwrap();
        let st = SessionStore::at(d.path().to_path_buf());
        st.save("http://h", &Saved { token: "T".into(), user_id: "U".into(), user: "u".into() }).unwrap();
        for e in std::fs::read_dir(d.path()).unwrap() {
            std::fs::write(e.unwrap().path(), "garbage").unwrap();
        }
        assert!(st.load("http://h", "u").is_none());
    })();
    }
}
