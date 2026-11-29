//! Fetching a camera still (W913): a JPEG or PNG over http(s), politely and safely. Only image
//! content is accepted, bodies are capped, the scheme is checked, and a conditional request is made
//! when the server gave an ETag, so an unchanged picture costs almost nothing.

use std::io::Read;
use std::time::Duration;

pub const MAX_BYTES: u64 = 4_000_000;
const UA: &str = "neighbourhood-video camera viewer";

#[derive(Debug, Clone, PartialEq)]
pub enum StillError {
    BadUrl,
    /// A non-image body (an error page, a login wall).
    NotAnImage,
    TooLarge,
    Http(u16),
    Network(String),
}

impl std::fmt::Display for StillError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StillError::BadUrl => write!(f, "this camera's address is not usable"),
            StillError::NotAnImage => write!(f, "the camera sent something that is not a picture"),
            StillError::TooLarge => write!(f, "the picture is too large"),
            StillError::Http(c) => write!(f, "the camera's server answered {c}"),
            // The transport detail (a URL and socket error) is noise to a viewer; it stays in the value for logs.
            StillError::Network(_) => write!(f, "could not reach the camera"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fetched {
    /// A new picture, with the ETag to send next time.
    Image { bytes: Vec<u8>, etag: Option<String> },
    /// The server said nothing changed.
    Unchanged,
}

pub fn url_ok(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && !url.contains(char::is_whitespace)
}

/// JPEG, PNG or GIF by magic bytes (the content type alone is not trusted).
pub fn looks_like_image(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8, 0xFF]) || b.starts_with(&[0x89, b'P', b'N', b'G']) || b.starts_with(b"GIF8")
}

pub fn fetch(url: &str, etag: Option<&str>) -> Result<Fetched, StillError> {
    if !url_ok(url) {
        return Err(StillError::BadUrl);
    }
    let mut req = ureq::get(url).set("User-Agent", UA).set("Accept", "image/*,*/*;q=0.5").timeout(Duration::from_secs(12));
    if let Some(t) = etag {
        req = req.set("If-None-Match", t);
    }
    match req.call() {
        // ureq hands a 304 back as an ordinary response, not an error.
        Ok(resp) if resp.status() == 304 => Ok(Fetched::Unchanged),
        Ok(resp) => {
            let new_etag = resp.header("ETag").map(String::from);
            let mut b = Vec::new();
            resp.into_reader().take(MAX_BYTES + 1).read_to_end(&mut b).map_err(|e| StillError::Network(e.to_string()))?;
            if b.len() as u64 > MAX_BYTES {
                return Err(StillError::TooLarge);
            }
            if !looks_like_image(&b) {
                return Err(StillError::NotAnImage);
            }
            Ok(Fetched::Image { bytes: b, etag: new_etag })
        }
        Err(ureq::Error::Status(304, _)) => Ok(Fetched::Unchanged),
        Err(ureq::Error::Status(c, _)) => Err(StillError::Http(c)),
        Err(e) => Err(StillError::Network(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    /// A one-shot local server: answers each connection with the next canned response.
    fn serve(responses: Vec<Vec<u8>>) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for r in responses {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = s.write_all(&r);
            }
        });
        format!("http://{addr}/cam.jpg")
    }

    fn http(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut v = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n", body.len()).into_bytes();
        v.extend_from_slice(body);
        v
    }

    const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0];

    #[test]
    fn a_picture_comes_back_with_its_etag_and_an_unchanged_picture_is_a_cheap_304() {
        // Merged from `a_picture_comes_back_with_its_etag` and `an_unchanged_picture_is_a_cheap_304`; each runs in its own closure.
        (|| {
        let url = serve(vec![http("200 OK", "Content-Type: image/jpeg\r\nETag: \"abc\"\r\n", JPEG)]);
        assert_eq!(fetch(&url, None), Ok(Fetched::Image { bytes: JPEG.to_vec(), etag: Some("\"abc\"".into()) }));
    })();
        (|| {
        let url = serve(vec![http("304 Not Modified", "", b"")]);
        assert_eq!(fetch(&url, Some("\"abc\"")), Ok(Fetched::Unchanged));
    })();
    }

    #[test]
    fn an_error_page_is_not_shown_as_a_picture_and_a_network_failure_reads_plainly_without_technical_detail() {
        // Merged from `an_error_page_is_not_shown_as_a_picture` and `a_network_failure_reads_plainly_without_technical_detail`; each runs in its own closure.
        (|| {
        let url = serve(vec![http("200 OK", "Content-Type: text/html\r\n", b"<html>please log in</html>")]);
        assert_eq!(fetch(&url, None), Err(StillError::NotAnImage), "the bytes decide, not the content type");
    })();
        (|| {
        let e = StillError::Network("http://127.0.0.1:1/x: Connection Failed: Connect error: refused".into());
        assert_eq!(e.to_string(), "could not reach the camera");
    })();
    }

    #[test]
    fn http_errors_are_reported_plainly_and_oversize_bodies_are_refused() {
        // Merged from `http_errors_are_reported_plainly` and `oversize_bodies_are_refused`; each runs in its own closure.
        (|| {
        let url = serve(vec![http("503 Service Unavailable", "", b"")]);
        assert_eq!(fetch(&url, None), Err(StillError::Http(503)));
        assert!(StillError::Http(503).to_string().contains("503"));
    })();
        (|| {
        let mut big = JPEG.to_vec();
        big.resize(MAX_BYTES as usize + 10, 0);
        let url = serve(vec![http("200 OK", "", &big)]);
        assert_eq!(fetch(&url, None), Err(StillError::TooLarge));
    })();
    }

    #[test]
    fn only_http_and_https_urls_are_fetched_and_image_magic_bytes() {
        // Merged from `only_http_and_https_urls_are_fetched` and `image_magic_bytes`; each runs in its own closure.
        (|| {
        for bad in ["file:///etc/passwd", "ftp://x/a.jpg", "javascript:alert(1)", "https://x/a b.jpg", ""] {
            assert_eq!(fetch(bad, None), Err(StillError::BadUrl), "{bad}");
        }
        assert!(url_ok("https://x/a.jpg") && url_ok("http://127.0.0.1:8/a.jpg"));
    })();
        (|| {
        assert!(looks_like_image(JPEG) && looks_like_image(&[0x89, b'P', b'N', b'G', 1]) && looks_like_image(b"GIF89a"));
        assert!(!looks_like_image(b"<html>") && !looks_like_image(b""));
    })();
    }
}
