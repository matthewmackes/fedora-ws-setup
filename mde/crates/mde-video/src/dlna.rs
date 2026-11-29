//! DLNA / UPnP media servers (W711): SSDP discovery, ContentDirectory Browse, DIDL-Lite parsing.
//! Read-only: this only ever sends `Browse` and fetches the device description.

use anyhow::{bail, Context, Result};
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct MediaServer {
    pub name: String,
    /// Absolute ContentDirectory control URL.
    pub control_url: String,
    pub location: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DlnaEntry {
    pub id: String,
    pub parent_id: String,
    pub title: String,
    /// `object.container…` entries are folders.
    pub is_container: bool,
    pub class: String,
    pub child_count: Option<u32>,
    /// Playable URL (the first `res` that looks like video).
    pub url: Option<String>,
    pub mime: Option<String>,
    pub duration_secs: Option<u64>,
    pub size: Option<u64>,
    pub resolution: Option<String>,
    pub art_url: Option<String>,
    /// External subtitle file (`sec:CaptionInfoEx` / `pv:subtitleFileUri`).
    pub subtitle_url: Option<String>,
}

impl DlnaEntry {
    pub fn is_video(&self) -> bool {
        !self.is_container && (self.class.contains("videoItem") || self.mime.as_deref().is_some_and(|m| m.starts_with("video/")))
    }
}

/// "H:MM:SS(.mmm)" → seconds.
pub fn parse_duration(s: &str) -> Option<u64> {
    let mut it = s.trim().split(':');
    let (h, m, sec) = (it.next()?, it.next()?, it.next()?);
    let sec: f64 = sec.parse().ok()?;
    Some(h.parse::<u64>().ok()? * 3600 + m.parse::<u64>().ok()? * 60 + sec as u64)
}

/// Parse the `Result` DIDL-Lite document of a Browse response.
pub fn parse_didl(xml: &str) -> Vec<DlnaEntry> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return vec![] };
    let text = |n: roxmltree::Node, name: &str| n.children().find(|c| c.tag_name().name() == name).and_then(|c| c.text()).map(|t| t.trim().to_string());
    doc.root_element()
        .children()
        .filter(|n| n.is_element() && matches!(n.tag_name().name(), "container" | "item"))
        .map(|n| {
            let class = text(n, "class").unwrap_or_default();
            let is_container = n.tag_name().name() == "container" || class.starts_with("object.container");
            // Prefer a video res; fall back to the first one.
            let res: Vec<_> = n.children().filter(|c| c.tag_name().name() == "res").collect();
            let chosen = res.iter().find(|r| r.attribute("protocolInfo").is_some_and(|p| p.contains("video/"))).or_else(|| res.first());
            let mime = chosen.and_then(|r| r.attribute("protocolInfo")).and_then(|p| p.split(':').nth(2)).map(str::to_string);
            let subtitle = n.children().find(|c| matches!(c.tag_name().name(), "CaptionInfoEx" | "subtitleFileUri")).and_then(|c| c.text()).map(|t| t.trim().to_string()).filter(|u| u.starts_with("http"));
            DlnaEntry {
                id: n.attribute("id").unwrap_or_default().to_string(),
                parent_id: n.attribute("parentID").unwrap_or_default().to_string(),
                title: text(n, "title").unwrap_or_default(),
                is_container,
                class,
                child_count: n.attribute("childCount").and_then(|c| c.parse().ok()),
                url: if is_container { None } else { chosen.and_then(|r| r.text()).map(|t| t.trim().to_string()) },
                mime,
                duration_secs: chosen.and_then(|r| r.attribute("duration")).and_then(parse_duration),
                size: chosen.and_then(|r| r.attribute("size")).and_then(|s| s.parse().ok()),
                resolution: chosen.and_then(|r| r.attribute("resolution")).map(str::to_string),
                art_url: text(n, "albumArtURI"),
                subtitle_url: subtitle,
            }
        })
        .collect()
}

/// The SOAP envelope for a Browse call.
pub fn browse_request(object_id: &str, start: u32, count: u32) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:Browse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1"><ObjectID>{}</ObjectID><BrowseFlag>BrowseDirectChildren</BrowseFlag><Filter>*</Filter><StartingIndex>{start}</StartingIndex><RequestedCount>{count}</RequestedCount><SortCriteria></SortCriteria></u:Browse></s:Body></s:Envelope>"#,
        esc(object_id)
    )
}

/// Pull `(Result DIDL, TotalMatches)` out of a Browse response.
pub fn parse_browse_response(soap: &str) -> Result<(Vec<DlnaEntry>, u32)> {
    let doc = roxmltree::Document::parse(soap).context("the server's reply was not XML")?;
    let find = |name: &str| doc.descendants().find(|n| n.tag_name().name() == name).and_then(|n| n.text()).map(str::to_string);
    if let Some(fault) = doc.descendants().find(|n| n.tag_name().name() == "errorDescription").and_then(|n| n.text()) {
        bail!("the server refused: {fault}");
    }
    let didl = find("Result").context("no Result in the Browse reply")?;
    let total = find("TotalMatches").and_then(|t| t.parse().ok()).unwrap_or(0);
    Ok((parse_didl(&didl), total))
}

/// Friendly name and ContentDirectory control URL from a device description.
pub fn parse_description(xml: &str, location: &str) -> Option<MediaServer> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let name = doc.descendants().find(|n| n.tag_name().name() == "friendlyName")?.text()?.trim().to_string();
    let service = doc.descendants().filter(|n| n.tag_name().name() == "service").find(|s| s.children().any(|c| c.tag_name().name() == "serviceType" && c.text().is_some_and(|t| t.contains("ContentDirectory"))))?;
    let control = service.children().find(|c| c.tag_name().name() == "controlURL")?.text()?.trim().to_string();
    let url = if control.starts_with("http") {
        control
    } else {
        let origin = location.split('/').take(3).collect::<Vec<_>>().join("/");
        format!("{origin}/{}", control.trim_start_matches('/'))
    };
    Some(MediaServer { name, control_url: url, location: location.to_string() })
}

/// Find DLNA media servers on the LAN (SSDP), then read each description.
pub fn discover(timeout: Duration) -> Vec<MediaServer> {
    let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else { return vec![] };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(400)));
    let msg = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: urn:schemas-upnp-org:device:MediaServer:1\r\n\r\n";
    let _ = sock.send_to(msg.as_bytes(), SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900));
    let mut locations: Vec<String> = vec![];
    let start = Instant::now();
    let mut buf = [0u8; 2048];
    while start.elapsed() < timeout {
        if let Ok((n, _)) = sock.recv_from(&mut buf) {
            let text = String::from_utf8_lossy(&buf[..n]);
            if let Some(l) = text.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("location")).map(|(_, v)| v.trim().to_string())) {
                if !locations.contains(&l) {
                    locations.push(l);
                }
            }
        }
    }
    let mut out: Vec<MediaServer> = locations
        .iter()
        .filter_map(|loc| {
            let body = ureq::get(loc).timeout(Duration::from_secs(3)).call().ok()?.into_string().ok()?;
            parse_description(&body, loc)
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// One page of a container's children and the total count.
pub fn browse(server: &MediaServer, object_id: &str, start: u32, count: u32) -> Result<(Vec<DlnaEntry>, u32)> {
    let resp = ureq::post(&server.control_url)
        .timeout(Duration::from_secs(10))
        .set("Content-Type", "text/xml; charset=\"utf-8\"")
        .set("SOAPACTION", "\"urn:schemas-upnp-org:service:ContentDirectory:1#Browse\"")
        .send_string(&browse_request(object_id, start, count))
        .map_err(|e| match e {
            // UPnP errors arrive as HTTP 500 with a SOAP fault in the body.
            ureq::Error::Status(c, r) => anyhow::anyhow!("HTTP {c}: {}", r.into_string().unwrap_or_default().chars().take(200).collect::<String>()),
            e => anyhow::anyhow!("{}", e.kind()),
        })?
        .into_string()?;
    parse_browse_response(&resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIDL: &str = r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:sec="http://www.sec.co.kr/" xmlns:dlna="urn:schemas-dlna-org:metadata-1-0/">
<container id="64" parentID="0" childCount="12" restricted="1"><dc:title>Movies</dc:title><upnp:class>object.container.storageFolder</upnp:class></container>
<item id="64$1" parentID="64" restricted="1"><dc:title>Big Buck Bunny &amp; Friends</dc:title><upnp:class>object.item.videoItem</upnp:class><upnp:albumArtURI dlna:profileID="JPEG_TN">http://h:8200/AlbumArt/1.jpg</upnp:albumArtURI><sec:CaptionInfoEx sec:type="srt">http://h:8200/Captions/1.srt</sec:CaptionInfoEx>
<res size="276134947" duration="0:09:56.000" resolution="1280x720" protocolInfo="http-get:*:video/x-matroska:DLNA.ORG_OP=01">http://h:8200/MediaItems/1.mkv</res></item>
<item id="64$2" parentID="64"><dc:title>Song</dc:title><upnp:class>object.item.audioItem.musicTrack</upnp:class><res protocolInfo="http-get:*:audio/mpeg:*">http://h:8200/MediaItems/2.mp3</res></item>
</DIDL-Lite>"#;

    #[test]
    fn didl_entries_are_parsed_with_folders_video_art_and_captions_and_durations_parse() {
        // Merged from `didl_entries_are_parsed_with_folders_video_art_and_captions` and `durations_parse`; each runs in its own closure.
        (|| {
        let e = parse_didl(DIDL);
        assert_eq!(e.len(), 3);
        assert!(e[0].is_container && e[0].title == "Movies" && e[0].child_count == Some(12) && e[0].url.is_none() && !e[0].is_video());
        let v = &e[1];
        assert_eq!(v.title, "Big Buck Bunny & Friends", "entities are decoded");
        assert!(v.is_video() && v.url.as_deref() == Some("http://h:8200/MediaItems/1.mkv"));
        assert_eq!((v.mime.as_deref(), v.duration_secs, v.size, v.resolution.as_deref()), (Some("video/x-matroska"), Some(596), Some(276_134_947), Some("1280x720")));
        assert_eq!(v.art_url.as_deref(), Some("http://h:8200/AlbumArt/1.jpg"));
        assert_eq!(v.subtitle_url.as_deref(), Some("http://h:8200/Captions/1.srt"));
        assert!(!e[2].is_video(), "audio is not listed as video");
        assert!(parse_didl("not xml").is_empty());
    })();
        (|| {
        assert_eq!(parse_duration("1:02:03.500"), Some(3723));
        assert_eq!(parse_duration("0:00:09"), Some(9));
        assert_eq!(parse_duration("garbage"), None);
    })();
    }

    #[test]
    fn browse_requests_are_escaped_and_responses_unwrapped_and_device_descriptions_give_the_content_directory_url() {
        // Merged from `browse_requests_are_escaped_and_responses_unwrapped` and `device_descriptions_give_the_content_directory_url`; each runs in its own closure.
        (|| {
        let r = browse_request("a&b<c>", 20, 50);
        assert!(r.contains("<ObjectID>a&amp;b&lt;c&gt;</ObjectID>") && r.contains("<StartingIndex>20</StartingIndex>") && r.contains("<RequestedCount>50</RequestedCount>"));
        let esc = DIDL.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let soap = format!(r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:BrowseResponse xmlns:u="urn:schemas-upnp-org:service:ContentDirectory:1"><Result>{esc}</Result><NumberReturned>3</NumberReturned><TotalMatches>40</TotalMatches></u:BrowseResponse></s:Body></s:Envelope>"#);
        let (entries, total) = parse_browse_response(&soap).unwrap();
        assert_eq!((entries.len(), total), (3, 40));
        let fault = r#"<s:Envelope xmlns:s="x"><s:Body><s:Fault><detail><UPnPError><errorCode>701</errorCode><errorDescription>No such object</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>"#;
        assert!(format!("{}", parse_browse_response(fault).unwrap_err()).contains("No such object"));
        assert!(parse_browse_response("<x/>").is_err());
    })();
        (|| {
        let xml = r#"<root xmlns="urn:schemas-upnp-org:device-1-0"><device><friendlyName>fileserver: minidlna</friendlyName><serviceList>
<service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType><controlURL>/ctl/ConnectionManager</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:ContentDirectory:1</serviceType><controlURL>/ctl/ContentDir</controlURL></service></serviceList></device></root>"#;
        let s = parse_description(xml, "http://172.20.0.2:8200/rootDesc.xml").unwrap();
        assert_eq!((s.name.as_str(), s.control_url.as_str()), ("fileserver: minidlna", "http://172.20.0.2:8200/ctl/ContentDir"));
        assert!(parse_description("<root><device><friendlyName>Renderer</friendlyName></device></root>", "http://h/d.xml").is_none(), "a device without ContentDirectory is not a media server");
        let abs = xml.replace("/ctl/ContentDir", "http://other:1/cd");
        assert_eq!(parse_description(&abs, "http://h:1/d.xml").unwrap().control_url, "http://other:1/cd");
    })();
    }
}
