//! The tiny network seam: tests use a fake, production uses [`UreqHttp`].

use std::io::Read;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// The server answered with a non-success status (404 means "no such page").
    Status(u16),
    /// Connect/read failure, timeout, or a body over the size cap.
    Transport(String),
}

pub trait Http: Send + Sync {
    /// GET `url`, returning at most `max_bytes` of body (more is an error).
    fn get(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, HttpError>;
}

/// Generic client identity: no machine, user or account detail (R8).
pub const USER_AGENT: &str = "neighbourhood-leanback/0.1 (guide metadata lookup)";

pub struct UreqHttp {
    agent: ureq::Agent,
}

impl Default for UreqHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqHttp {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(4))
            .timeout_read(Duration::from_secs(6))
            .timeout_write(Duration::from_secs(4))
            .timeout(Duration::from_secs(12))
            .user_agent(USER_AGENT)
            .redirects(3)
            .build();
        Self { agent }
    }
}

impl Http for UreqHttp {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, HttpError> {
        let resp = match self.agent.get(url).call() {
            Ok(r) => r,
            Err(ureq::Error::Status(code, _)) => return Err(HttpError::Status(code)),
            Err(e) => return Err(HttpError::Transport(e.to_string())),
        };
        let mut body = Vec::new();
        resp.into_reader()
            .take(max_bytes as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|e| HttpError::Transport(e.to_string()))?;
        if body.len() > max_bytes {
            return Err(HttpError::Transport(format!("body larger than {max_bytes} bytes")));
        }
        Ok(body)
    }
}
