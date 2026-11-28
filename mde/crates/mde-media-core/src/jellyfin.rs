//! One Jellyfin client for every Neighbourhood app (Music, Video, Network Neighbourhood).
//!
//! Owns: URL normalisation, the `MediaBrowser` auth header, sign-in (password,
//! API key, Quick Connect), authenticated GET/POST/DELETE, paged item queries,
//! image URLs and typed errors. App-specific item mapping stays in each app.
//!
//! The transport is the [`Http`] trait so tests (and recorded-response replay,
//! W706) never need a network.

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

// ---------------------------------------------------------------- errors ---

/// Typed failure. `Display` keeps ureq's `http status: NNN` wording because
/// Network Neighbourhood's diagnose step classifies errors by that text.
#[derive(Debug)]
pub enum Error {
    /// 401/403: bad credentials or a revoked/expired token.
    Unauthorized,
    /// Could not talk to the server at all (DNS, refused, timeout, TLS).
    Unreachable(String),
    /// Any other HTTP error status.
    Server { code: u16, body: String },
    /// The server answered, but not with what we expected.
    BadResponse(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unauthorized => write!(f, "http status: 401"),
            Error::Unreachable(m) => write!(f, "{m}"),
            Error::Server { code, body } if body.is_empty() => write!(f, "http status: {code}"),
            Error::Server { code, body } => write!(f, "http status: {code} ({body})"),
            Error::BadResponse(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for Error {}

// ------------------------------------------------------------- transport ---

#[derive(Debug, Clone)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Value>,
    pub timeout: Duration,
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// Blocking HTTP transport. `Err` means "no HTTP response"; any status (even 500)
/// is returned as `Ok(Response)` and judged by the [`Client`].
pub trait Http: Send + Sync {
    fn send(&self, req: &Request) -> std::result::Result<Response, Error>;
}

/// Production transport over `ureq`.
pub struct UreqHttp;

impl Http for UreqHttp {
    fn send(&self, req: &Request) -> std::result::Result<Response, Error> {
        let mut r = ureq::request(req.method, &req.url).timeout(req.timeout);
        for (k, v) in &req.headers {
            r = r.set(k, v);
        }
        let result = match &req.body {
            Some(body) => r.send_json(body.clone()),
            None => r.call(),
        };
        let resp = match result {
            Ok(resp) => resp,
            // Hand back non-2xx responses so the client can classify them.
            Err(ureq::Error::Status(_, resp)) => resp,
            Err(e) => return Err(Error::Unreachable(e.to_string())),
        };
        let status = resp.status();
        let content_type = resp.content_type().to_string();
        let mut body = Vec::new();
        use std::io::Read;
        resp.into_reader().take(64 * 1024 * 1024).read_to_end(&mut body).map_err(|e| Error::Unreachable(e.to_string()))?;
        Ok(Response { status, content_type, body })
    }
}

// ----------------------------------------------------------------- client ---

/// How this app identifies itself in the `MediaBrowser` header.
#[derive(Debug, Clone)]
pub struct ClientInfo {
    pub client: String,
    pub device: String,
    pub device_id: String,
    pub version: String,
}

impl ClientInfo {
    pub fn new(client: &str, device_id: &str) -> Self {
        Self {
            client: client.into(),
            device: "MDE".into(),
            device_id: device_id.into(),
            version: "2026.0".into(),
        }
    }
}

/// Add `http://` when missing and trim trailing slashes.
pub fn normalize_http_url(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        return s.trim_end_matches('/').to_string();
    }
    if let Some(rest) = s.strip_prefix("https:") {
        return format!("https://{}", rest.trim_start_matches('/')).trim_end_matches('/').to_string();
    }
    if let Some(rest) = s.strip_prefix("http:") {
        return format!("http://{}", rest.trim_start_matches('/')).trim_end_matches('/').to_string();
    }
    if s.starts_with("//") {
        return format!("http:{s}").trim_end_matches('/').to_string();
    }
    format!("http://{s}").trim_end_matches('/').to_string()
}

/// Result of a successful sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Auth {
    pub token: String,
    pub user_id: String,
}

/// Quick Connect handshake state, as returned by `/QuickConnect/Initiate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickConnect {
    /// The 6-digit code the user approves in another Jellyfin client.
    pub code: String,
    /// Opaque id to poll with.
    pub secret: String,
}

#[derive(Clone)]
pub struct Client {
    http: Arc<dyn Http>,
    base: String,
    token: String,
    user_id: String,
    /// Shown as `UserId` in the header before sign-in (NN passes the username).
    user: String,
    info: ClientInfo,
    timeout: Duration,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print the token.
        f.debug_struct("Client").field("base", &self.base).field("user_id", &self.user_id).finish()
    }
}

impl Client {
    pub fn new(base: &str, info: ClientInfo) -> Self {
        Self::with_http(base, info, Arc::new(UreqHttp))
    }

    pub fn with_http(base: &str, info: ClientInfo, http: Arc<dyn Http>) -> Self {
        Self {
            http,
            base: normalize_http_url(base),
            token: String::new(),
            user_id: String::new(),
            user: String::new(),
            info,
            timeout: Duration::from_secs(20),
        }
    }

    pub fn timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }

    /// Resume a saved session without a network call.
    pub fn with_session(mut self, token: &str, user_id: &str) -> Self {
        self.token = token.into();
        self.user_id = user_id.into();
        self
    }

    /// Display name used in the `UserId` header field before sign-in.
    pub fn with_user_hint(mut self, user: &str) -> Self {
        self.user = user.into();
        self
    }

    pub fn base(&self) -> &str {
        &self.base
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn user_id(&self) -> &str {
        &self.user_id
    }
    pub fn device_id(&self) -> &str {
        &self.info.device_id
    }
    pub fn is_signed_in(&self) -> bool {
        !self.token.is_empty()
    }

    /// `MediaBrowser Client="…", Device="…", DeviceId="…", Version="…"[, UserId][, Token]`.
    pub fn auth_header(&self) -> String {
        let mut h = format!(
            "MediaBrowser Client=\"{}\", Device=\"{}\", DeviceId=\"{}\", Version=\"{}\"",
            self.info.client, self.info.device, self.info.device_id, self.info.version
        );
        let uid = if self.user_id.is_empty() { &self.user } else { &self.user_id };
        if !uid.is_empty() {
            h.push_str(&format!(", UserId=\"{uid}\""));
        }
        if !self.token.is_empty() {
            h.push_str(&format!(", Token=\"{}\"", self.token));
        }
        h
    }

    fn request(&self, method: &'static str, url: String, body: Option<Value>) -> Request {
        let header = self.auth_header();
        let mut headers = vec![
            ("Authorization".to_string(), header.clone()),
            // Pre-10.9 servers only read this one.
            ("X-Emby-Authorization".to_string(), header),
        ];
        if !self.token.is_empty() {
            headers.push(("X-Emby-Token".into(), self.token.clone()));
        }
        Request { method, url, headers, body, timeout: self.timeout }
    }

    fn execute(&self, req: Request) -> std::result::Result<Response, Error> {
        let resp = self.http.send(&req)?;
        match resp.status {
            200..=299 => Ok(resp),
            401 | 403 => Err(Error::Unauthorized),
            code => Err(Error::Server {
                code,
                body: String::from_utf8_lossy(&resp.body).chars().take(200).collect::<String>().trim().to_string(),
            }),
        }
    }

    fn json_of(resp: &Response) -> Value {
        if resp.body.is_empty() || !resp.content_type.contains("json") {
            return Value::Null;
        }
        serde_json::from_slice(&resp.body).unwrap_or(Value::Null)
    }

    /// GET `path` (starting with `/`) and parse JSON.
    pub fn get(&self, path: &str) -> Result<Value> {
        self.get_url(&format!("{}{path}", self.base))
    }

    /// GET an absolute URL (used by NN, which builds full URLs).
    pub fn get_url(&self, url: &str) -> Result<Value> {
        let resp = self.execute(self.request("GET", url.to_string(), None)).with_context(|| format!("GET {}", redact(url)))?;
        serde_json::from_slice(&resp.body).map_err(|e| Error::BadResponse(format!("invalid JSON: {e}"))).map_err(Into::into)
    }

    /// POST JSON. Returns the JSON body, or `Null` for an empty or non-JSON reply.
    pub fn post_json(&self, path: &str, body: Value) -> Result<Value> {
        let resp = self
            .execute(self.request("POST", format!("{}{path}", self.base), Some(body)))
            .with_context(|| format!("POST {path}"))?;
        Ok(Self::json_of(&resp))
    }

    pub fn post_empty(&self, path: &str) -> Result<()> {
        self.execute(self.request("POST", format!("{}{path}", self.base), None))
            .with_context(|| format!("POST {path}"))?;
        Ok(())
    }

    pub fn delete(&self, path: &str) -> Result<()> {
        self.execute(self.request("DELETE", format!("{}{path}", self.base), None))
            .with_context(|| format!("DELETE {path}"))?;
        Ok(())
    }

    // ---- sign-in -----------------------------------------------------------

    fn adopt(&mut self, v: &Value) -> Result<Auth> {
        let token = v.get("AccessToken").and_then(|t| t.as_str()).unwrap_or("");
        let uid = v.pointer("/User/Id").and_then(|t| t.as_str()).unwrap_or("");
        if token.is_empty() || uid.is_empty() {
            return Err(Error::BadResponse("Jellyfin login failed: unexpected reply".into()).into());
        }
        self.token = token.into();
        self.user_id = uid.into();
        Ok(Auth { token: token.into(), user_id: uid.into() })
    }

    /// `POST /Users/AuthenticateByName`. On success the client is signed in.
    pub fn authenticate_by_name(&mut self, username: &str, password: &str) -> Result<Auth> {
        // Sign-in is sent without a token, even if one was resumed.
        let mut anon = self.clone();
        anon.token.clear();
        let resp = anon
            .execute(anon.request("POST", format!("{}/Users/AuthenticateByName", self.base), Some(json!({ "Username": username, "Pw": password }))))
            .context("Jellyfin login failed")?;
        self.adopt(&Self::json_of(&resp))
    }

    /// Treat `key` as an API key: valid if `/System/Info` accepts it. Resolves the
    /// user id via `/Users/Me` when the key is a user token (empty for admin keys).
    pub fn use_api_key(&mut self, key: &str) -> Result<()> {
        let mut probe = self.clone();
        probe.token = key.into();
        probe.get("/System/Info")?;
        self.token = key.into();
        self.user_id = probe
            .get("/Users/Me")
            .ok()
            .and_then(|me| me.get("Id").and_then(|v| v.as_str()).map(str::to_string))
            .unwrap_or_default();
        Ok(())
    }

    /// `POST /Sessions/Logout`: revoke this client's token on the server and forget it.
    pub fn logout(&mut self) -> Result<()> {
        if self.token.is_empty() {
            return Ok(());
        }
        self.post_empty("/Sessions/Logout")?;
        self.token.clear();
        self.user_id.clear();
        Ok(())
    }

    /// `GET /Users/{id}`: cheap check that a saved session is still valid.
    pub fn validate_session(&self) -> Result<()> {
        if self.user_id.is_empty() {
            bail!("no user id to validate");
        }
        self.get(&format!("/Users/{}", self.user_id)).map(|_| ())
    }

    /// Whether the server has Quick Connect enabled.
    pub fn quick_connect_enabled(&self) -> bool {
        self.get_url(&format!("{}/QuickConnect/Enabled", self.base)).ok().and_then(|v| v.as_bool()).unwrap_or(false)
    }

    /// Start Quick Connect: show `code` to the user and poll with `secret`.
    pub fn quick_connect_initiate(&self) -> Result<QuickConnect> {
        let v = self.post_json("/QuickConnect/Initiate", Value::Null)?;
        let code = v.get("Code").and_then(|c| c.as_str()).unwrap_or("");
        let secret = v.get("Secret").and_then(|c| c.as_str()).unwrap_or("");
        if code.is_empty() || secret.is_empty() {
            bail!("Quick Connect is not available on this server");
        }
        Ok(QuickConnect { code: code.into(), secret: secret.into() })
    }

    /// Poll once. `Ok(true)` once approved in another client.
    pub fn quick_connect_poll(&self, qc: &QuickConnect) -> Result<bool> {
        let v = self.get(&format!("/QuickConnect/Connect?secret={}", urlencoding::encode(&qc.secret)))?;
        Ok(v.get("Authenticated").and_then(|a| a.as_bool()).unwrap_or(false))
    }

    /// Exchange an approved Quick Connect secret for a session.
    pub fn quick_connect_finish(&mut self, qc: &QuickConnect) -> Result<Auth> {
        let mut anon = self.clone();
        anon.token.clear();
        let resp = anon
            .execute(anon.request(
                "POST",
                format!("{}/Users/AuthenticateWithQuickConnect", self.base),
                Some(json!({ "Secret": qc.secret })),
            ))
            .context("Quick Connect sign-in failed")?;
        self.adopt(&Self::json_of(&resp))
    }

    // ---- items & images ----------------------------------------------------

    /// `/Users/{id}/Items?{query}` → the `Items` array.
    pub fn items(&self, query: &str) -> Result<Vec<Value>> {
        let v = self.get(&format!("/Users/{}/Items?{query}", self.user_id))?;
        Ok(v.get("Items").and_then(|i| i.as_array()).cloned().unwrap_or_default())
    }

    /// Walk `StartIndex` until `TotalRecordCount` is covered (hard cap 100k).
    pub fn items_paged(&self, query: &str) -> Result<Vec<Value>> {
        const PAGE: u64 = 200;
        let mut start = 0u64;
        let mut out = Vec::new();
        loop {
            let sep = if query.is_empty() { "" } else { "&" };
            let v = self.get(&format!("/Users/{}/Items?{query}{sep}Limit={PAGE}&StartIndex={start}", self.user_id))?;
            let batch = v.get("Items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
            let n = batch.len() as u64;
            let total = v.get("TotalRecordCount").and_then(|t| t.as_u64());
            out.extend(batch);
            if n == 0 {
                break;
            }
            start += n;
            if total.is_some_and(|t| start >= t) || (total.is_none() && n < PAGE) || start > 100_000 {
                break;
            }
        }
        Ok(out)
    }

    /// Image URL with the token as `api_key` (what image widgets and GStreamer can fetch).
    pub fn image_url(&self, item_id: &str, kind: &str, max_height: u32) -> Option<String> {
        if item_id.is_empty() {
            return None;
        }
        Some(format!("{}/Items/{item_id}/Images/{kind}?api_key={}&maxHeight={max_height}", self.base, self.token))
    }
}

/// Strip query strings (they can carry `api_key`) before logging a URL.
fn redact(url: &str) -> &str {
    url.split('?').next().unwrap_or(url)
}

// ------------------------------------------------------------------ tests ---

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Scripted transport: pops responses in order and records requests.
    struct Mock {
        replies: Mutex<Vec<std::result::Result<Response, Error>>>,
        seen: Mutex<Vec<Request>>,
    }
    impl Mock {
        fn new(replies: Vec<std::result::Result<Response, Error>>) -> Arc<Self> {
            Arc::new(Self { replies: Mutex::new(replies.into_iter().rev().collect()), seen: Mutex::new(vec![]) })
        }
    }
    impl Http for Mock {
        fn send(&self, req: &Request) -> std::result::Result<Response, Error> {
            self.seen.lock().unwrap().push(req.clone());
            self.replies.lock().unwrap().pop().expect("unscripted request")
        }
    }

    fn json_resp(status: u16, v: Value) -> std::result::Result<Response, Error> {
        Ok(Response { status, content_type: "application/json".into(), body: v.to_string().into_bytes() })
    }

    fn client(mock: &Arc<Mock>) -> Client {
        Client::with_http("jf.local:8096/", ClientInfo::new("TestApp", "dev-1"), mock.clone())
    }

    #[test]
    fn url_normalisation() {
        assert_eq!(normalize_http_url(" jf.local:8096/ "), "http://jf.local:8096");
        assert_eq!(normalize_http_url("https://x/"), "https://x");
        assert_eq!(normalize_http_url("http:x"), "http://x");
        assert_eq!(normalize_http_url("//x"), "http://x");
        assert_eq!(normalize_http_url(""), "");
    }

    #[test]
    fn header_carries_identity_user_and_token() {
        let m = Mock::new(vec![]);
        let c = client(&m);
        assert_eq!(
            c.auth_header(),
            "MediaBrowser Client=\"TestApp\", Device=\"MDE\", DeviceId=\"dev-1\", Version=\"2026.0\""
        );
        let c = c.with_user_hint("bob").with_session("tok", "uid1");
        let h = c.auth_header();
        assert!(h.contains("UserId=\"uid1\"") && h.ends_with("Token=\"tok\""), "{h}");
    }

    #[test]
    fn sign_in_adopts_token_and_sends_no_stale_token() {
        let m = Mock::new(vec![json_resp(200, json!({"AccessToken":"T","User":{"Id":"U"}}))]);
        let mut c = client(&m).with_session("stale", "old");
        let auth = c.authenticate_by_name("bob", "pw").unwrap();
        assert_eq!(auth, Auth { token: "T".into(), user_id: "U".into() });
        assert!(c.is_signed_in() && c.user_id() == "U");
        let seen = m.seen.lock().unwrap();
        assert_eq!(seen[0].url, "http://jf.local:8096/Users/AuthenticateByName");
        assert!(!seen[0].headers.iter().any(|(k, _)| k == "X-Emby-Token"), "stale token must not be sent");
        assert!(!seen[0].headers[0].1.contains("stale"));
        assert_eq!(seen[0].body.as_ref().unwrap()["Pw"], "pw");
    }

    #[test]
    fn unauthorized_is_typed_and_keeps_diagnose_wording() {
        let m = Mock::new(vec![Ok(Response { status: 401, content_type: String::new(), body: vec![] })]);
        let mut c = client(&m);
        let err = c.authenticate_by_name("bob", "bad").unwrap_err();
        assert!(matches!(err.downcast_ref::<Error>(), Some(Error::Unauthorized)));
        // NN's diagnose() matches this exact text:
        assert!(format!("{err:#}").contains("http status: 401"), "{err:#}");
        assert!(!c.is_signed_in());
    }

    #[test]
    fn server_error_and_unreachable_are_distinct() {
        let m = Mock::new(vec![
            Ok(Response { status: 500, content_type: String::new(), body: b"boom".to_vec() }),
            Err(Error::Unreachable("Connection refused".into())),
        ]);
        let c = client(&m).with_session("t", "u");
        let e1 = c.get("/x").unwrap_err();
        assert!(matches!(e1.downcast_ref::<Error>(), Some(Error::Server { code: 500, .. })));
        let e2 = c.get("/x").unwrap_err();
        assert!(matches!(e2.downcast_ref::<Error>(), Some(Error::Unreachable(_))));
        assert!(format!("{e2:#}").contains("Connection refused"));
    }

    #[test]
    fn malformed_login_reply_is_rejected() {
        let m = Mock::new(vec![json_resp(200, json!({"nothing": true}))]);
        let mut c = client(&m);
        let err = c.authenticate_by_name("bob", "pw").unwrap_err();
        assert!(format!("{err:#}").contains("unexpected reply"));
        assert!(!c.is_signed_in());
    }

    #[test]
    fn quick_connect_flow() {
        let m = Mock::new(vec![
            json_resp(200, json!({"Code":"123456","Secret":"s3"})),
            json_resp(200, json!({"Authenticated": false})),
            json_resp(200, json!({"Authenticated": true})),
            json_resp(200, json!({"AccessToken":"QT","User":{"Id":"QU"}})),
        ]);
        let mut c = client(&m);
        let qc = c.quick_connect_initiate().unwrap();
        assert_eq!(qc.code, "123456");
        assert!(!c.quick_connect_poll(&qc).unwrap());
        assert!(c.quick_connect_poll(&qc).unwrap());
        let auth = c.quick_connect_finish(&qc).unwrap();
        assert_eq!(auth.token, "QT");
        assert_eq!(m.seen.lock().unwrap()[3].body.as_ref().unwrap()["Secret"], "s3");
    }

    #[test]
    fn quick_connect_unavailable_gives_a_clear_error() {
        let m = Mock::new(vec![json_resp(200, json!({}))]);
        let err = client(&m).quick_connect_initiate().unwrap_err();
        assert!(format!("{err}").contains("not available"));
    }

    #[test]
    fn api_key_mode_resolves_user_when_possible() {
        let m = Mock::new(vec![json_resp(200, json!({"Version":"10"})), json_resp(200, json!({"Id":"me"}))]);
        let mut c = client(&m);
        c.use_api_key("KEY").unwrap();
        assert_eq!((c.token(), c.user_id()), ("KEY", "me"));
        // Admin key: /Users/Me fails, still signed in.
        let m = Mock::new(vec![json_resp(200, json!({})), Ok(Response { status: 400, content_type: String::new(), body: vec![] })]);
        let mut c = client(&m);
        c.use_api_key("ADMIN").unwrap();
        assert_eq!((c.token(), c.user_id()), ("ADMIN", ""));
        // Bad key is rejected.
        let m = Mock::new(vec![Ok(Response { status: 401, content_type: String::new(), body: vec![] })]);
        assert!(client(&m).use_api_key("bad").is_err());
    }

    #[test]
    fn paging_walks_until_total() {
        let page = |n: usize, total: u64| json_resp(200, json!({"Items": vec![json!({}); n], "TotalRecordCount": total}));
        let m = Mock::new(vec![page(200, 450), page(200, 450), page(50, 450)]);
        let c = client(&m).with_session("t", "u");
        assert_eq!(c.items_paged("IncludeItemTypes=Movie").unwrap().len(), 450);
        let seen = m.seen.lock().unwrap();
        assert!(seen[1].url.ends_with("Limit=200&StartIndex=200"), "{}", seen[1].url);
        assert!(seen[2].url.ends_with("StartIndex=400"));
    }

    #[test]
    fn debug_never_leaks_the_token_and_errors_redact_query() {
        let m = Mock::new(vec![Ok(Response { status: 500, content_type: String::new(), body: vec![] })]);
        let c = client(&m).with_session("SECRET-TOKEN", "u");
        assert!(!format!("{c:?}").contains("SECRET-TOKEN"));
        let err = c.get_url("http://h/Items?api_key=SECRET-TOKEN").unwrap_err();
        assert!(!format!("{err:#}").contains("SECRET-TOKEN"), "{err:#}");
    }

    #[test]
    fn image_url_shape() {
        let m = Mock::new(vec![]);
        let c = client(&m).with_session("t", "u");
        assert_eq!(c.image_url("abc", "Primary", 400).unwrap(), "http://jf.local:8096/Items/abc/Images/Primary?api_key=t&maxHeight=400");
        assert!(c.image_url("", "Primary", 400).is_none());
    }
}
