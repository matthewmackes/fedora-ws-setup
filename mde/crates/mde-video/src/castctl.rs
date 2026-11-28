//! A cast target the player can drive, whatever it is (a Chromecast TV, a Jellyfin client).
//!
//! Design rule: THIS APP IS ONLY A REMOTE. The device pulls the media straight from the Jellyfin
//! server; nothing is proxied or re-served through this machine. `is_direct` checks that for the
//! URLs we hand to devices.

use mde_media_core::cast::chromecast::{MediaState, Session};

pub trait CastControl: Send {
    /// Device name for the UI.
    fn name(&self) -> &str;
    fn state(&self) -> MediaState;
    fn pause(&self);
    fn play(&self);
    fn seek(&self, secs: f64);
    /// Stop playback on the device and let go of it.
    fn stop(self: Box<Self>);
}

/// A Chromecast session.
pub struct ChromecastCtl {
    pub name: String,
    pub session: Session,
}

impl CastControl for ChromecastCtl {
    fn name(&self) -> &str {
        &self.name
    }
    fn state(&self) -> MediaState {
        self.session.state()
    }
    fn pause(&self) {
        self.session.pause();
    }
    fn play(&self) {
        self.session.play();
    }
    fn seek(&self, secs: f64) {
        self.session.seek(secs);
    }
    fn stop(self: Box<Self>) {
        self.session.stop();
    }
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    // `host:port` or `[v6]:port`
    let host = if let Some(v6) = authority.strip_prefix('[') { v6.split(']').next()? } else { authority.split(':').next()? };
    Some(host.to_ascii_lowercase())
}

/// True when `media_url` points at the Jellyfin server itself, i.e. the device will fetch from the
/// server directly and this machine is not an extra hop.
pub fn is_direct(media_url: &str, server_base: &str) -> bool {
    match (host_of(media_url), host_of(server_base)) {
        (Some(m), Some(s)) => m == s,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_means_the_media_host_is_the_server() {
        let server = "http://172.20.0.2:8096";
        assert!(is_direct("http://172.20.0.2:8096/Videos/abc/stream?static=true&api_key=T", server));
        assert!(is_direct("http://172.20.0.2:8096/videos/abc/master.m3u8?x=1", server));
        assert!(!is_direct("http://172.20.146.73:41234/clip.mp4", server), "this laptop's file server is a hop");
        assert!(!is_direct("http://172.20.0.22:8096/x", server), "another host");
        assert!(is_direct("http://NAS.local:8096/a", "http://nas.local:8096"), "case-insensitive");
        assert!(!is_direct("not a url", server) && !is_direct(server, "junk"));
        assert!(is_direct("http://[fd00::2]:8096/a", "http://[fd00::2]:8096"));
        // userinfo must not be mistaken for the host
        assert!(!is_direct("http://172.20.0.2@evil.example/x", server));
    }
}
