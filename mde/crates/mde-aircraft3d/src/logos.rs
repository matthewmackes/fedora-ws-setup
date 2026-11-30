//! Carrier and maker logos (W1083), open-licensed only: the owner holds no logo licence and chose Wikimedia Commons files whose
//! licence permits reuse (public domain, CC0, CC BY, CC BY-SA). Every file is checked against Commons' own licence record when it
//! is downloaded, the licence is kept beside the picture, and anything else is refused (a text badge stands in). Commons flags most
//! airline logos "trademarked": they are copyright-free, but the marks themselves still belong to their owners, so the credit says
//! so. The file titles below were checked against Commons on 2026-11-30.

/// (ICAO callsign prefix, Commons file title) for the carriers seen around Buffalo whose logos are on Commons under an open licence.
pub const CARRIER_LOGOS: [(&str, &str); 10] = [
    ("ACA", "Air Canada logo.svg"), ("ASA", "Alaska Airlines logo.svg"), ("DAL", "Delta logo.svg"), ("FDX", "FedEx Express.svg"), ("FFT", "Frontier Airlines logo.svg"),
    ("JBU", "JetBlue Airways Logo.svg"), ("NKS", "Spirit Airlines logo.svg"), ("SWA", "Southwest Airlines logo 2014.svg"), ("UPS", "United Parcel Service logo 2014.svg"), ("WJA", "WestJet Logo.svg"),
];

/// (maker key, display name, Commons file title).
pub const MAKER_LOGOS: [(&str, &str, &str); 5] = [
    ("boeing", "Boeing", "Boeing full logo.svg"), ("airbus", "Airbus", "Airbus Logo 2017.svg"), ("embraer", "Embraer", "Embraer logo.svg"),
    ("bombardier", "Bombardier", "Bombardier Logo.svg"), ("piper", "Piper", "Piper Aircraft logo.svg"),
];

/// The maker of a model (by file stem), when it has a logo.
pub fn maker_of(stem: &str) -> Option<&'static str> {
    match stem {
        s if s.starts_with('a') && s.len() == 4 && s[1..].chars().all(|c| c.is_ascii_digit()) => Some("airbus"),
        "beluga" => Some("airbus"),
        s if s.starts_with('b') && s.len() == 4 && s[1..].chars().all(|c| c.is_ascii_digit()) => Some("boeing"),
        "e170" | "e190" => Some("embraer"),
        "crj700" | "crj900" | "cs100" | "cs300" | "q400" => Some("bombardier"),
        "pa28" => Some("piper"),
        _ => None,
    }
}

pub fn carrier_logo_title(callsign_prefix: &str) -> Option<&'static str> {
    CARRIER_LOGOS.iter().find(|(p, _)| *p == callsign_prefix).map(|(_, t)| *t)
}

pub fn maker_logo_title(maker: &str) -> Option<&'static str> {
    MAKER_LOGOS.iter().find(|(k, _, _)| *k == maker).map(|(_, _, t)| *t)
}

/// Is this Commons licence name one we accept? Public domain, CC0, CC BY and CC BY-SA of any version; nothing non-commercial,
/// no-derivatives, fair-use or unnamed.
pub fn licence_ok(name: &str) -> bool {
    let n = name.trim();
    let lower = n.to_ascii_lowercase();
    if lower.is_empty() || lower.contains("nc") && lower.contains("cc") || lower.contains("-nd") || lower.contains("fair use") || lower.contains("all rights reserved") {
        return false;
    }
    lower == "public domain" || lower == "cc0" || lower.starts_with("cc0 ") || lower.starts_with("cc by ") || lower.starts_with("cc by-sa ") || lower.starts_with("pd ") || lower.starts_with("public domain ")
}

/// What Commons says about one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub title: String,
    pub thumb_url: String,
    pub licence: String,
    /// Commons' "Restrictions" field: "trademarked" for most airline logos.
    pub restrictions: String,
}

impl Info {
    /// The line to show beside the logo: where it is from, its licence and, where Commons says so, that the mark is a trademark.
    pub fn credit(&self, owner: &str) -> String {
        let tm = if self.restrictions.to_ascii_lowercase().contains("trademark") { format!("; the {owner} mark is a trademark of its owner") } else { String::new() };
        format!("Logo: Wikimedia Commons, {}{tm}", self.licence)
    }
}

/// One credit line for several logos: "Logos: Wikimedia Commons (Public domain); the Southwest Airlines and Boeing marks are
/// trademarks of their owners". `shown` is (owner, licence, flagged as trademarked by Commons) per logo; empty gives "".
pub fn combined_credit(shown: &[(String, String, bool)]) -> String {
    if shown.is_empty() {
        return String::new();
    }
    let mut licences: Vec<&str> = vec![];
    for (_, l, _) in shown {
        if !licences.contains(&l.as_str()) {
            licences.push(l);
        }
    }
    let owners: Vec<&str> = shown.iter().filter(|(_, _, tm)| *tm).map(|(o, _, _)| o.as_str()).collect();
    let tm = match owners.len() {
        0 => String::new(),
        1 => format!("; the {} mark is a trademark of its owner", owners[0]),
        2 => format!("; the {} and {} marks are trademarks of their owners", owners[0], owners[1]),
        _ => format!("; the {} and {} marks are trademarks of their owners", owners[..owners.len() - 1].join(", "), owners[owners.len() - 1]),
    };
    format!("{}: Wikimedia Commons ({}){tm}", if shown.len() == 1 { "Logo" } else { "Logos" }, licences.join(", "))
}

/// Parse Commons' `action=query&prop=imageinfo&iiprop=extmetadata|url&iiurlwidth=N` reply for one file. `None` when the file is
/// missing or has no picture. The licence is not judged here (see [`licence_ok`]).
pub fn parse_info(json: &str) -> Option<Info> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let page = v["query"]["pages"].as_object()?.values().next()?;
    if page.get("missing").is_some() {
        return None;
    }
    let ii = page["imageinfo"].as_array()?.first()?;
    let text = |k: &str| ii["extmetadata"][k]["value"].as_str().unwrap_or("").to_string();
    Some(Info { title: page["title"].as_str()?.to_string(), thumb_url: ii["thumburl"].as_str().or_else(|| ii["url"].as_str())?.to_string(), licence: text("LicenseShortName"), restrictions: text("Restrictions") })
}

#[cfg(feature = "net")]
pub use fetch::{cached, ensure, ensure_in, Logo};

#[cfg(feature = "net")]
mod fetch {
    use super::*;
    use std::path::{Path, PathBuf};

    pub const API: &str = "https://commons.wikimedia.org/w/api.php";

    /// A logo on disk with what Commons said about it.
    #[derive(Debug, Clone)]
    pub struct Logo {
        pub path: PathBuf,
        pub info: Info,
    }

    pub fn dir() -> PathBuf {
        super::super::cache::dir().parent().map(|p| p.join("logos")).unwrap_or_else(|| PathBuf::from("logos"))
    }

    fn key_of(title: &str) -> String {
        title.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
    }

    fn encode(title: &str) -> String {
        title.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_' { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
    }

    /// The logo for a Commons file title: from the cache, else checked against Commons' licence record and downloaded. A file whose
    /// licence is not acceptable is refused with the reason, and nothing is kept. Blocking: call from a worker thread.
    pub fn ensure_in(base: &Path, title: &str, api: &str) -> Result<Logo, String> {
        use std::io::Read;
        let key = key_of(title);
        let (png, meta) = (base.join(format!("{key}.png")), base.join(format!("{key}.json")));
        if let (Ok(bytes), Ok(json)) = (std::fs::read(&png), std::fs::read_to_string(&meta)) {
            if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
                if let Some(info) = parse_cached(&json) {
                    return Ok(Logo { path: png, info });
                }
            }
        }
        let url = format!("{api}?action=query&titles=File:{}&prop=imageinfo&iiprop=extmetadata%7Curl&iiurlwidth=160&format=json&origin=*", encode(title));
        let get = |u: &str, limit: u64| -> Result<Vec<u8>, String> {
            let r = ureq::get(u).set("User-Agent", "neighbourhood aircraft logos (local app)").timeout(std::time::Duration::from_secs(30)).call().map_err(|e| format!("{e}"))?;
            let mut v = Vec::new();
            r.into_reader().take(limit).read_to_end(&mut v).map_err(|e| e.to_string())?;
            Ok(v)
        };
        let reply = get(&url, 200_000)?;
        let info = parse_info(&String::from_utf8_lossy(&reply)).ok_or_else(|| format!("Commons has no picture for {title}"))?;
        if !licence_ok(&info.licence) {
            return Err(format!("{title}: the licence \"{}\" is not one that is accepted", info.licence));
        }
        let bytes = get(&info.thumb_url, 600_000)?;
        if !bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            return Err(format!("{title}: the picture did not come back as a PNG"));
        }
        std::fs::create_dir_all(base).map_err(|e| e.to_string())?;
        std::fs::write(&png, &bytes).map_err(|e| e.to_string())?;
        std::fs::write(&meta, serde_json::json!({"title": info.title, "thumb_url": info.thumb_url, "licence": info.licence, "restrictions": info.restrictions}).to_string()).map_err(|e| e.to_string())?;
        Ok(Logo { path: png, info })
    }

    /// The logo when it is already on disk (and still passes the licence check), without any network.
    pub fn cached(title: &str) -> Option<Logo> {
        let base = dir();
        let key = key_of(title);
        let (png, meta) = (base.join(format!("{key}.png")), base.join(format!("{key}.json")));
        let bytes = std::fs::read(&png).ok()?;
        bytes.starts_with(&[0x89, b'P', b'N', b'G']).then_some(())?;
        Some(Logo { path: png, info: parse_cached(&std::fs::read_to_string(meta).ok()?)? })
    }

    pub fn ensure(title: &str) -> Result<Logo, String> {
        ensure_in(&dir(), title, API)
    }

    fn parse_cached(json: &str) -> Option<Info> {
        let v: serde_json::Value = serde_json::from_str(json).ok()?;
        let g = |k: &str| v[k].as_str().map(String::from);
        let info = Info { title: g("title")?, thumb_url: g("thumb_url")?, licence: g("licence")?, restrictions: g("restrictions").unwrap_or_default() };
        licence_ok(&info.licence).then_some(info)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::{Read, Write};

        const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0, 0, 0, 0, 0];

        /// A mock of the Commons API and its thumbnail host on one local port.
        fn serve() -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", l.local_addr().unwrap());
            let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let (b2, h2) = (base.clone(), hits.clone());
            std::thread::spawn(move || {
                for _ in 0..12 {
                    let Ok((mut s, _)) = l.accept() else { return };
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    h2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let (ctype, body): (&str, Vec<u8>) = if req.starts_with("GET /thumb.png") {
                        ("image/png", PNG.to_vec())
                    } else if req.contains("Good") {
                        ("application/json", format!(r#"{{"query":{{"pages":{{"1":{{"title":"File:Good.svg","imageinfo":[{{"thumburl":"{b2}/thumb.png","extmetadata":{{"LicenseShortName":{{"value":"Public domain"}},"Restrictions":{{"value":"trademarked"}}}}}}]}}}}}}}}"#).into_bytes())
                    } else if req.contains("Bad") {
                        ("application/json", format!(r#"{{"query":{{"pages":{{"2":{{"title":"File:Bad.svg","imageinfo":[{{"thumburl":"{b2}/thumb.png","extmetadata":{{"LicenseShortName":{{"value":"CC BY-NC 4.0"}}}}}}]}}}}}}}}"#).into_bytes())
                    } else {
                        ("application/json", br#"{"query":{"pages":{"-1":{"title":"File:Nope.svg","missing":""}}}}"#.to_vec())
                    };
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                    let _ = s.write_all(&body);
                }
            });
            (format!("{base}/w/api.php"), hits)
        }

        /// Network check (run with `--ignored --features net`): two real logos from the real Commons, licence checked.
        #[test]
        #[ignore]
        fn live_real_logos_download_with_their_licence() {
            let d = std::env::temp_dir().join(format!("a3d-logos-live-{}", std::process::id()));
            for title in ["Delta logo.svg", "Boeing full logo.svg"] {
                let l = ensure_in(&d, title, API).unwrap_or_else(|e| panic!("{title}: {e}"));
                eprintln!("{title}: {} bytes, licence {:?}, restrictions {:?}, saved {}", std::fs::metadata(&l.path).unwrap().len(), l.info.licence, l.info.restrictions, l.path.display());
                assert!(licence_ok(&l.info.licence));
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        }

        #[test]
        fn an_open_licensed_logo_is_downloaded_once_with_its_licence_kept_and_others_are_refused() {
            let (api, hits) = serve();
            let d = std::env::temp_dir().join(format!("a3d-logos-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            let logo = ensure_in(&d, "Good.svg", &api).unwrap();
            assert!(logo.path.exists() && logo.info.licence == "Public domain" && logo.info.restrictions == "trademarked");
            let after_first = hits.load(std::sync::atomic::Ordering::SeqCst);
            assert_eq!(after_first, 2, "one query and one picture");
            let again = ensure_in(&d, "Good.svg", &api).unwrap();
            assert_eq!(again.info, logo.info, "the licence comes back from the sidecar");
            assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), after_first, "a cache hit asks nobody");
            let bad = ensure_in(&d, "Bad.svg", &api).unwrap_err();
            assert!(bad.contains("CC BY-NC 4.0") && bad.contains("not one that is accepted"), "{bad}");
            assert!(!d.join("Bad_svg.png").exists(), "nothing kept for a refused licence");
            assert!(ensure_in(&d, "Nope.svg", &api).unwrap_err().contains("no picture"));
            let _ = std::fs::remove_dir_all(&d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_open_licences_are_accepted_and_non_commercial_or_unnamed_ones_are_not() {
        for ok in ["Public domain", "CC0", "CC BY 4.0", "CC BY-SA 4.0", "CC BY-SA 3.0", "CC BY 2.0"] {
            assert!(licence_ok(ok), "{ok}");
        }
        for bad in ["", "Fair use", "CC BY-NC 4.0", "CC BY-NC-SA 3.0", "CC BY-ND 4.0", "All rights reserved", "Attribution", "GFDL"] {
            assert!(!licence_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn commons_replies_are_read_into_a_title_a_picture_a_licence_and_the_trademark_flag() {
        let json = r#"{"query":{"pages":{"123":{"title":"File:Delta logo.svg","imageinfo":[{"thumburl":"https://upload.wikimedia.org/x/240px-Delta_logo.svg.png","url":"https://upload.wikimedia.org/x/Delta_logo.svg","extmetadata":{"LicenseShortName":{"value":"Public domain"},"Restrictions":{"value":"trademarked"}}}]}}}}"#;
        let i = parse_info(json).unwrap();
        assert_eq!((i.title.as_str(), i.licence.as_str(), i.restrictions.as_str()), ("File:Delta logo.svg", "Public domain", "trademarked"));
        assert!(i.thumb_url.ends_with(".png"));
        assert_eq!(i.credit("Delta"), "Logo: Wikimedia Commons, Public domain; the Delta mark is a trademark of its owner");
        let plain = Info { restrictions: String::new(), ..i.clone() };
        assert_eq!(plain.credit("X"), "Logo: Wikimedia Commons, Public domain");
        assert!(parse_info(r#"{"query":{"pages":{"-1":{"title":"File:Nope.svg","missing":""}}}}"#).is_none());
        assert!(parse_info("nonsense").is_none() && parse_info("{}").is_none());
    }

    #[test]
    fn one_credit_line_names_the_licences_once_and_the_trademark_owners_in_plain_words() {
        let t = |o: &str, l: &str, tm: bool| (o.to_string(), l.to_string(), tm);
        assert_eq!(combined_credit(&[]), "");
        assert_eq!(combined_credit(&[t("Delta", "Public domain", true)]), "Logo: Wikimedia Commons (Public domain); the Delta mark is a trademark of its owner");
        assert_eq!(combined_credit(&[t("Southwest Airlines", "Public domain", true), t("Boeing", "Public domain", true)]), "Logos: Wikimedia Commons (Public domain); the Southwest Airlines and Boeing marks are trademarks of their owners");
        assert_eq!(combined_credit(&[t("A", "CC BY-SA 4.0", false), t("B", "Public domain", true)]), "Logos: Wikimedia Commons (CC BY-SA 4.0, Public domain); the B mark is a trademark of its owner");
        assert_eq!(combined_credit(&[t("A", "CC0", true), t("B", "CC0", true), t("C", "CC0", true)]), "Logos: Wikimedia Commons (CC0); the A, B and C marks are trademarks of their owners");
    }

    #[test]
    fn carriers_and_makers_map_to_their_files_and_unknowns_have_no_logo() {
        assert_eq!(carrier_logo_title("DAL"), Some("Delta logo.svg"));
        assert_eq!(carrier_logo_title("AAL"), None, "American's logo is not on Commons under an open licence (checked)");
        assert_eq!(maker_of("a320"), Some("airbus"));
        assert_eq!(maker_of("b738"), Some("boeing"));
        assert_eq!(maker_of("e75l"), None);
        assert_eq!(maker_of("e190"), Some("embraer"));
        assert_eq!(maker_of("crj900"), Some("bombardier"));
        assert_eq!(maker_of("atr42"), None);
        assert_eq!(maker_of("heli"), None);
        assert_eq!(maker_logo_title("boeing"), Some("Boeing full logo.svg"));
        // Every model's maker, when it has one, has a logo entry.
        for (stem, _) in crate::catalog::MODELS.iter() {
            if let Some(m) = maker_of(stem) {
                assert!(maker_logo_title(m).is_some(), "{stem} -> {m}");
            }
        }
        // Every carrier with a logo also has a tint entry (so the two tables stay in step).
        for (p, _) in CARRIER_LOGOS.iter() {
            assert!(crate::tint::carrier(&format!("{p}123")).is_some(), "{p} has a logo but no carrier tint");
        }
    }
}
