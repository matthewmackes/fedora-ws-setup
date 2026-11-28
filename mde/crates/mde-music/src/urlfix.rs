//! Normalize media-server base/stream URLs so GStreamer and HTTP clients agree.

/// Ensure `http://` / `https://` form. Fixes `http:host` / `https:host` corruption.
pub use mde_media_core::jellyfin::normalize_http_url;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_missing_slashes() {
        assert_eq!(
            normalize_http_url("http:172.20.0.2:4040"),
            "http://172.20.0.2:4040"
        );
        assert_eq!(
            normalize_http_url("http://172.20.0.2:4040/"),
            "http://172.20.0.2:4040"
        );
        assert_eq!(
            normalize_http_url("https:example.com/path"),
            "https://example.com/path"
        );
    }
}
