use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use super::cache::Clock;
use super::http::{Http, HttpError};

pub struct TempDir(pub PathBuf);
impl TempDir {
    pub fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!("leanback-meta-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone)]
pub struct FakeClock(pub Arc<AtomicI64>);
impl FakeClock {
    pub fn new(t: i64) -> Self {
        Self(Arc::new(AtomicI64::new(t)))
    }
    pub fn advance(&self, s: i64) {
        self.0.fetch_add(s, Ordering::SeqCst);
    }
}
impl Clock for FakeClock {
    fn now(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Scripted network: answers by URL substring and records every URL requested.
#[derive(Clone, Default)]
pub struct FakeHttp {
    pub routes: Arc<Mutex<Vec<(String, Result<Vec<u8>, HttpError>)>>>,
    pub requests: Arc<Mutex<Vec<String>>>,
}
impl FakeHttp {
    pub fn route(self, contains: &str, r: Result<&str, HttpError>) -> Self {
        self.routes.lock().unwrap().push((contains.into(), r.map(|s| s.as_bytes().to_vec())));
        self
    }
    pub fn route_bytes(self, contains: &str, b: Vec<u8>) -> Self {
        self.routes.lock().unwrap().push((contains.into(), Ok(b)));
        self
    }
    pub fn urls(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}
impl Http for FakeHttp {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, HttpError> {
        self.requests.lock().unwrap().push(url.to_string());
        for (k, r) in self.routes.lock().unwrap().iter() {
            if url.contains(k.as_str()) {
                return match r {
                    Ok(b) if b.len() > max_bytes => Err(HttpError::Transport("too big".into())),
                    other => other.clone(),
                };
            }
        }
        Err(HttpError::Status(404))
    }
}
