use super::MediaBackend;
use crate::model::*;
use anyhow::{bail, Context, Result};
use md5::{Digest, Md5};
use serde_json::Value;
use uuid::Uuid;

/// Subsonic encodes a one-item list as a JSON object and a longer list as an array.
fn json_vec(value: Option<&Value>) -> Vec<Value> {
    match value {
        Some(Value::Array(items)) => items.clone(),
        Some(item @ Value::Object(_)) => vec![item.clone()],
        _ => Vec::new(),
    }
}

fn json_id_value(value: Option<&Value>) -> Option<String> {
    value.and_then(|v| {
        v.as_str()
            .map(|s| s.to_string())
            .or_else(|| v.as_i64().map(|n| n.to_string()))
            .or_else(|| v.as_u64().map(|n| n.to_string()))
    })
}

/// Prefer modern OpenSubsonic, then fall back until the server accepts `v=`.
/// Error 30 = "Server must upgrade" → our advertised version is too new.
const API_VERSION_CANDIDATES: &[&str] = &[
    "1.16.1", "1.16.0", "1.15.0", "1.14.0", "1.13.0", "1.12.0", "1.11.0", "1.10.2",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthMode {
    /// md5(password + salt) — Subsonic ≥ 1.13.0
    Token,
    /// Cleartext / enc:hex — needed for older servers and some LDAP setups
    Password,
}

pub struct SubsonicBackend {
    name: String,
    base: String,
    user: String,
    password: String,
    client: String,
    api_version: String,
    auth_mode: AuthMode,
}

impl SubsonicBackend {
    pub fn connect(server: &ServerTarget) -> Result<Self> {
        let mut be = Self {
            name: server.name.clone(),
            base: crate::urlfix::normalize_http_url(&server.base_url),
            user: if server.username.is_empty() {
                "admin".into()
            } else {
                server.username.clone()
            },
            password: server.password.clone(),
            client: "NeighbourhoodMusic".into(),
            api_version: API_VERSION_CANDIDATES[0].into(),
            auth_mode: AuthMode::Token,
        };
        be.negotiate()?;
        Ok(be)
    }

    /// `getTopSongs` wants an artist name. Resolve an id when possible.
    fn artist_display_name(&self, artist_id: &str) -> Option<String> {
        if !artist_id.chars().any(|c| c.is_ascii_digit()) && artist_id.contains(' ') {
            return Some(artist_id.to_string());
        }
        let v = self
            .get(
                "getArtist.view",
                &format!("id={}", urlencoding::encode(artist_id)),
            )
            .ok()?;
        v.pointer("/subsonic-response/artist/name")
            .and_then(|x| x.as_str())
            .map(str::to_string)
            .filter(|s| !s.is_empty())
    }

    /// Pick an API version + auth mode the server accepts.
    fn negotiate(&mut self) -> Result<()> {
        let mut last_err = None;
        for &ver in API_VERSION_CANDIDATES {
            self.api_version = ver.to_string();
            // Token auth only exists since 1.13.0; older → password.
            let modes: &[AuthMode] = if Self::version_at_least(ver, "1.13.0") {
                &[AuthMode::Token, AuthMode::Password]
            } else {
                &[AuthMode::Password]
            };
            for &mode in modes {
                self.auth_mode = mode;
                match self.ping_raw() {
                    Ok(v) => {
                        if let Some(server_ver) = v
                            .pointer("/subsonic-response/version")
                            .and_then(|x| x.as_str())
                        {
                            // Advertise at most what the server implements.
                            self.api_version = Self::clamp_to_server(server_ver).to_string();
                        }
                        tracing::info!(
                            api_version = %self.api_version,
                            auth = ?self.auth_mode,
                            "Subsonic protocol negotiated"
                        );
                        return Ok(());
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        last_err = Some(e);
                        // 20: client too old for this server — keep trying higher isn't possible
                        // while walking downward; skip remaining auth modes for this ver.
                        if msg.contains("[20]") || msg.contains("Client must upgrade") {
                            break;
                        }
                        // 30: client too new — try older version (outer loop).
                        // 41: token auth rejected — try password mode.
                        continue;
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("Subsonic handshake failed")))
    }

    fn clamp_to_server(server_ver: &str) -> &str {
        for &c in API_VERSION_CANDIDATES {
            if Self::version_cmp(c, server_ver) <= 0 {
                return c;
            }
        }
        "1.13.0"
    }

    fn version_at_least(a: &str, b: &str) -> bool {
        Self::version_cmp(a, b) >= 0
    }

    /// Compare major.minor (.patch ignored for Subsonic rules).
    fn version_cmp(a: &str, b: &str) -> i32 {
        let parse = |s: &str| -> (i32, i32) {
            let mut parts = s.split('.');
            let maj = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
            let min = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
            (maj, min)
        };
        let (am, an) = parse(a);
        let (bm, bn) = parse(b);
        match am.cmp(&bm).then(an.cmp(&bn)) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        }
    }

    fn auth_qs(&self) -> String {
        let v = &self.api_version;
        let c = urlencoding::encode(&self.client);
        let u = urlencoding::encode(&self.user);
        match self.auth_mode {
            AuthMode::Token => {
                let salt = &Uuid::new_v4().simple().to_string()[..12];
                let mut hasher = Md5::new();
                hasher.update(format!("{}{salt}", self.password).as_bytes());
                let token = hex::encode(hasher.finalize());
                format!("u={u}&t={token}&s={salt}&v={v}&c={c}&f=json")
            }
            AuthMode::Password => {
                // enc:hex avoids some proxy/filter issues with special chars
                let enc = format!("enc:{}", hex::encode(self.password.as_bytes()));
                format!(
                    "u={u}&p={}&v={v}&c={c}&f=json",
                    urlencoding::encode(&enc)
                )
            }
        }
    }

    fn ping_raw(&self) -> Result<Value> {
        self.get_unchecked("ping.view", "")
    }

    fn get_unchecked(&self, method: &str, extra: &str) -> Result<Value> {
        let url = if extra.is_empty() {
            format!("{}/rest/{method}?{}", self.base, self.auth_qs())
        } else {
            format!("{}/rest/{method}?{}&{extra}", self.base, self.auth_qs())
        };
        let resp = ureq::get(&url).call().with_context(|| format!("GET {method}"))?;
        let v: Value = resp.into_json()?;
        if let Some(status) = v.pointer("/subsonic-response/status").and_then(|s| s.as_str()) {
            if status != "ok" {
                let code = v
                    .pointer("/subsonic-response/error/code")
                    .and_then(|c| c.as_i64())
                    .unwrap_or(-1);
                let msg = v
                    .pointer("/subsonic-response/error/message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("subsonic error");
                bail!("[{code}] {msg}");
            }
        }
        Ok(v)
    }

    fn get(&self, method: &str, extra: &str) -> Result<Value> {
        self.get_unchecked(method, extra)
    }

    fn cover(&self, id: &str) -> Option<String> {
        if id.is_empty() {
            return None;
        }
        Some(crate::urlfix::normalize_http_url(&format!(
            "{}/rest/getCoverArt.view?{}&id={}",
            self.base,
            self.auth_qs(),
            urlencoding::encode(id)
        )))
    }

    fn stream(&self, id: &str, max_bit_rate: Option<u32>) -> String {
        let mut url = format!(
            "{}/rest/stream.view?{}&id={}",
            self.base,
            self.auth_qs(),
            urlencoding::encode(id)
        );
        if let Some(br) = max_bit_rate {
            url.push_str(&format!("&maxBitRate={br}"));
        }
        crate::urlfix::normalize_http_url(&url)
    }

    fn parse_track(&self, t: &Value) -> Track {
        let id = t.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        Track {
            title: t
                .get("title")
                .or_else(|| t.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("Track")
                .to_string(),
            artist: t
                .get("artist")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            artist_id: t
                .get("artistId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            album: t
                .get("album")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            album_id: t
                .get("albumId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            duration_secs: t.get("duration").and_then(|v| v.as_u64()),
            track_num: t.get("track").and_then(|v| v.as_u64()).map(|n| n as u32),
            cover_url: self.cover(t.get("coverArt").and_then(|v| v.as_str()).unwrap_or(&id)),
            stream_url: self.stream(&id, None),
            content_type: t
                .get("contentType")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            bit_rate: t.get("bitRate").and_then(|v| v.as_u64()).map(|n| n as u32),
            sample_rate: t
                .get("samplingRate")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32),
            format: t
                .get("suffix")
                .or_else(|| t.get("contentType"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            liked: t.get("starred").is_some(),
            source: SourceKind::Server,
            video_url: None,
            composer: composer_of(t),
            year: t.get("year").and_then(|v| v.as_u64()).filter(|y| *y >= 1000).map(|y| y as u32),
            genre: t.get("genre").and_then(|v| v.as_str()).map(str::trim).filter(|g| !g.is_empty()).map(String::from),
            id,
        }
    }

    fn parse_album(&self, a: &Value) -> Album {
        let id = a.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        Album {
            name: a
                .get("name")
                .or_else(|| a.get("album"))
                .and_then(|v| v.as_str())
                .unwrap_or("Album")
                .to_string(),
            artist: a
                .get("artist")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            artist_id: a
                .get("artistId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            year: a.get("year").and_then(|v| v.as_i64()).map(|y| y as i32),
            cover_url: self.cover(a.get("coverArt").and_then(|v| v.as_str()).unwrap_or(&id)),
            track_count: a.get("songCount").and_then(|v| v.as_u64()).map(|n| n as u32),
            source: SourceKind::Server,
            alt_ids: Vec::new(),
            id,
        }
    }

    fn album_list(&self, list_type: &str, size: u32) -> Result<Vec<Album>> {
        self.album_page(list_type, size, 0)
    }

    fn album_page(&self, list_type: &str, size: u32, offset: u32) -> Result<Vec<Album>> {
        let v = self.get(
            "getAlbumList2.view",
            &format!("type={list_type}&size={size}&offset={offset}"),
        )?;
        Ok(json_vec(v.pointer("/subsonic-response/albumList2/album"))
            .iter()
            .map(|a| self.parse_album(a))
            .collect())
    }
}

impl MediaBackend for SubsonicBackend {
    fn cover_for(&self, id: &str) -> Option<String> {
        self.cover(id)
    }

    fn kind(&self) -> BackendKind {
        BackendKind::Subsonic
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn ping(&self) -> Result<()> {
        self.get("ping.view", "")?;
        Ok(())
    }

    fn home_shelves(&self) -> Result<Vec<HomeShelf>> {
        let mut shelves = Vec::new();
        for (id, title, t) in [
            ("newest", "Recently added", "newest"),
            ("recent", "Recently played", "recent"),
            ("frequent", "Heavy rotation", "frequent"),
            ("random", "Jump back in", "random"),
            ("starred", "Liked albums", "starred"),
        ] {
            if let Ok(albums) = self.album_list(t, 20) {
                if !albums.is_empty() {
                    shelves.push(HomeShelf {
                        id: id.into(),
                        title: title.into(),
                        albums,
                        ..Default::default()
                    });
                }
            }
        }
        Ok(shelves)
    }

    fn songs(&self, limit: usize) -> Result<Vec<Track>> {
        // A search for two quote marks (an empty query) returns the whole library on Navidrome and OpenSubsonic servers; others answer with nothing.
        let v = self.get("search3.view", &format!("query=%22%22&artistCount=0&albumCount=0&songCount={limit}"))?;
        let mut tracks: Vec<Track> = json_vec(v.pointer("/subsonic-response/searchResult3").and_then(|r| r.get("song"))).iter().map(|t| self.parse_track(t)).collect();
        if tracks.is_empty() {
            // Airsonic and the like cannot list songs by search: take a random sample instead (not the whole library), then sort it.
            let v = self.get("getRandomSongs.view", &format!("size={}", limit.min(500)))?;
            tracks = json_vec(v.pointer("/subsonic-response/randomSongs").and_then(|r| r.get("song"))).iter().map(|t| self.parse_track(t)).collect();
        }
        tracks.sort_by_key(|t| t.title.to_lowercase());
        Ok(tracks)
    }

    fn search(&self, query: &str) -> Result<SearchResults> {
        let v = self.get(
            "search3.view",
            &format!("query={}&artistCount=25&albumCount=25&songCount=50", urlencoding::encode(query)),
        )?;
        let root = v.pointer("/subsonic-response/searchResult3");
        let artists = json_vec(root.and_then(|r| r.get("artist")))
            .iter()
            .map(|a| {
                let id = a.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                Artist {
                    name: a.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
                    cover_url: self.cover(a.get("coverArt").and_then(|v| v.as_str()).unwrap_or(&id)),
                    album_count: a.get("albumCount").and_then(|v| v.as_u64()).map(|n| n as u32),
                    id,
                }
            })
            .collect();
        let albums = json_vec(root.and_then(|r| r.get("album")))
            .iter()
            .map(|a| self.parse_album(a))
            .collect();
        let tracks = json_vec(root.and_then(|r| r.get("song")))
            .iter()
            .map(|t| self.parse_track(t))
            .collect();
        Ok(SearchResults {
            artists,
            albums,
            tracks,
            playlists: vec![],
        })
    }

    fn artists(&self) -> Result<Vec<Artist>> {
        let v = self.get("getArtists.view", "")?;
        let mut out = Vec::new();
        for idx in json_vec(v.pointer("/subsonic-response/artists/index")) {
            for a in json_vec(idx.get("artist")) {
                let id = a.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                out.push(Artist {
                    name: a.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
                    cover_url: self.cover(a.get("coverArt").and_then(|v| v.as_str()).unwrap_or(&id)),
                    album_count: a.get("albumCount").and_then(|v| v.as_u64()).map(|n| n as u32),
                    id,
                });
            }
        }
        Ok(out)
    }

    fn albums(&self) -> Result<Vec<Album>> {
        const PAGE: u32 = 500;
        let mut offset = 0u32;
        let mut out = Vec::new();
        loop {
            let page = self.album_page("alphabeticalByName", PAGE, offset)?;
            let n = page.len() as u32;
            out.extend(page);
            if n < PAGE {
                break;
            }
            offset = offset.saturating_add(n);
            if offset > 50_000 {
                break;
            }
        }
        Ok(out)
    }

    fn artist_albums(&self, artist_id: &str) -> Result<Vec<Album>> {
        let v = self.get("getArtist.view", &format!("id={}", urlencoding::encode(artist_id)))?;
        Ok(json_vec(v.pointer("/subsonic-response/artist/album"))
            .iter()
            .map(|a| self.parse_album(a))
            .collect())
    }

    fn album_tracks(&self, album_id: &str) -> Result<Vec<Track>> {
        let v = self.get("getAlbum.view", &format!("id={}", urlencoding::encode(album_id)))?;
        Ok(json_vec(v.pointer("/subsonic-response/album/song"))
            .iter()
            .map(|t| self.parse_track(t))
            .collect())
    }

    fn genres(&self) -> Result<Vec<Genre>> {
        let v = self.get("getGenres.view", "")?;
        Ok(parse_genres(&v))
    }

    fn genre_albums(&self, genre_id: &str) -> Result<Vec<Album>> {
        const PAGE: u32 = 500;
        let extra = format!("genre={}", urlencoding::encode(genre_id));
        let mut out = Vec::new();
        loop {
            let v = self.get("getAlbumList2.view", &format!("type=byGenre&{extra}&size={PAGE}&offset={}", out.len()))?;
            let page: Vec<Album> = json_vec(v.pointer("/subsonic-response/albumList2/album")).iter().map(|a| self.parse_album(a)).collect();
            let n = page.len() as u32;
            out.extend(page);
            if n < PAGE || out.len() > 20_000 {
                break;
            }
        }
        Ok(out)
    }

    fn playlists(&self) -> Result<Vec<Playlist>> {
        let v = self.get("getPlaylists.view", "")?;
        let arr = json_vec(v.pointer("/subsonic-response/playlists/playlist"));
        Ok(arr
            .iter()
            .map(|p| {
                let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                Playlist {
                    name: p.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
                    song_count: p.get("songCount").and_then(|v| v.as_u64()).map(|n| n as u32),
                    cover_url: self.cover(p.get("coverArt").and_then(|v| v.as_str()).unwrap_or(&id)),
                    owner: p
                        .get("owner")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    revision: p
                        .get("changed")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    tracks: vec![],
                    id,
                }
            })
            .collect())
    }

    fn playlist_tracks(&self, playlist_id: &str) -> Result<Vec<Track>> {
        let v = self.get(
            "getPlaylist.view",
            &format!("id={}", urlencoding::encode(playlist_id)),
        )?;
        Ok(json_vec(v.pointer("/subsonic-response/playlist/entry"))
            .iter()
            .map(|t| self.parse_track(t))
            .collect())
    }

    fn create_playlist(&self, name: &str) -> Result<Playlist> {
        let v = self.get(
            "createPlaylist.view",
            &format!("name={}", urlencoding::encode(name)),
        )?;
        let id = v
            .pointer("/subsonic-response/playlist/id")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        Ok(Playlist {
            id,
            name: name.into(),
            ..Default::default()
        })
    }

    fn update_playlist(&self, playlist_id: &str, name: &str, track_ids: &[String]) -> Result<()> {
        // recreate: clear by creating with songId list
        let mut extra = format!(
            "playlistId={}&name={}",
            urlencoding::encode(playlist_id),
            urlencoding::encode(name)
        );
        for id in track_ids {
            extra.push_str(&format!("&songId={}", urlencoding::encode(id)));
        }
        self.get("createPlaylist.view", &extra)?;
        Ok(())
    }

    fn delete_playlist(&self, playlist_id: &str) -> Result<()> {
        self.get(
            "deletePlaylist.view",
            &format!("id={}", urlencoding::encode(playlist_id)),
        )?;
        Ok(())
    }

    fn similar_tracks(&self, track_id: &str) -> Result<Vec<Track>> {
        // `getSimilarSongs` takes a song id (what a playing track has); `getSimilarSongs2` takes an artist id, so it is the fallback.
        let q = format!("id={}&count=50", urlencoding::encode(track_id));
        if let Ok(v) = self.get("getSimilarSongs.view", &q) {
            let tracks: Vec<Track> = json_vec(v.pointer("/subsonic-response/similarSongs/song")).iter().map(|t| self.parse_track(t)).collect();
            if !tracks.is_empty() {
                return Ok(tracks);
            }
        }
        let v = self.get("getSimilarSongs2.view", &q)?;
        Ok(json_vec(v.pointer("/subsonic-response/similarSongs2/song"))
            .iter()
            .map(|t| self.parse_track(t))
            .collect())
    }

    fn instant_mix(&self, item_id: &str) -> Result<Vec<Track>> {
        self.similar_tracks(item_id)
    }

    fn top_tracks(&self, artist_id: Option<&str>) -> Result<Vec<Track>> {
        if let Some(aid) = artist_id {
            let name = self.artist_display_name(aid).unwrap_or_else(|| aid.to_string());
            let v = self.get(
                "getTopSongs.view",
                &format!("artist={}&count=50", urlencoding::encode(&name)),
            )?;
            let arr = json_vec(v.pointer("/subsonic-response/topSongs/song"));
            if !arr.is_empty() {
                return Ok(arr.iter().map(|t| self.parse_track(t)).collect());
            }
        }
        Ok(self.album_list("frequent", 20)?.into_iter().flat_map(|a| {
            self.album_tracks(&a.id).unwrap_or_default()
        }).take(50).collect())
    }

    fn made_for_you(&self) -> Result<Vec<HomeShelf>> {
        let mut shelves = Vec::new();
        if let Ok(albums) = self.album_list("frequent", 20) {
            shelves.push(HomeShelf {
                id: "daily-mix".into(),
                title: "Daily Mix".into(),
                albums,
                ..Default::default()
            });
        }
        if let Ok(albums) = self.album_list("recent", 20) {
            shelves.push(HomeShelf {
                id: "on-repeat".into(),
                title: "On repeat".into(),
                albums,
                ..Default::default()
            });
        }
        if let Ok(tracks) = self.top_tracks(None) {
            shelves.push(HomeShelf {
                id: "top-songs".into(),
                title: "Your top songs".into(),
                tracks,
                ..Default::default()
            });
        }
        Ok(shelves)
    }

    fn radio_shelves(&self) -> Result<Vec<HomeShelf>> {
        let mut shelves = self.made_for_you()?;
        if let Ok(albums) = self.album_list("random", 20) {
            shelves.insert(
                0,
                HomeShelf {
                    id: "radio-random".into(),
                    title: "Station radar".into(),
                    albums,
                    ..Default::default()
                },
            );
        }
        Ok(shelves)
    }

    fn podcasts(&self) -> Result<Vec<Podcast>> {
        // OpenSubsonic / Airsonic-advanced getPodcasts
        let v = match self.get("getPodcasts.view", "includeEpisodes=false") {
            Ok(v) => v,
            Err(_) => return Ok(vec![]),
        };
        let arr = json_vec(v.pointer("/subsonic-response/podcasts/channel"));
        Ok(arr
            .iter()
            .map(|c| {
                let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                Podcast {
                    title: c
                        .get("title")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Podcast")
                        .into(),
                    description: c
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .into(),
                    cover_url: self.cover(c.get("coverArt").and_then(|v| v.as_str()).unwrap_or(&id)),
                    episode_count: None,
                    feed_url: c
                        .get("url")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| s.contains("://")),
                    id,
                }
            })
            .collect())
    }

    fn podcast_episodes(&self, podcast_id: &str) -> Result<Vec<PodcastEpisode>> {
        let v = self.get(
            "getPodcasts.view",
            &format!("id={}&includeEpisodes=true", urlencoding::encode(podcast_id)),
        )?;
        let channels = json_vec(v.pointer("/subsonic-response/podcasts/channel"));
        let mut eps = Vec::new();
        for ch in channels {
            let ch_id = json_id_value(ch.get("id")).unwrap_or_default();
            if !ch_id.is_empty() && ch_id != podcast_id {
                continue;
            }
            for e in json_vec(ch.get("episode")) {
                let id = json_id_value(e.get("id")).unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let status = e
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                // Prefer downloaded media; skip error/skipped shells without a stream.
                let stream_id = json_id_value(e.get("streamId"));
                let stream = if let Some(sid) = stream_id {
                    self.stream(&sid, None)
                } else if status == "completed" || status == "downloading" {
                    self.stream(&id, None)
                } else {
                    // Undownloaded — no playable server stream yet.
                    String::new()
                };
                if !stream.contains("://") {
                    continue;
                }
                eps.push(PodcastEpisode {
                    title: e.get("title").and_then(|v| v.as_str()).unwrap_or("").into(),
                    podcast_id: podcast_id.into(),
                    duration_secs: e
                        .get("duration")
                        .and_then(|v| v.as_u64())
                        .or_else(|| e.get("duration").and_then(|v| v.as_i64()).map(|n| n as u64)),
                    stream_url: stream,
                    cover_url: {
                        let art = json_id_value(e.get("coverArt")).unwrap_or_default();
                        self.cover(&art)
                    },
                    published: e
                        .get("publishDate")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    id,
                });
            }
        }
        Ok(eps)
    }

    fn subscribe_podcast(&self, feed_url: &str) -> Result<()> {
        let url = feed_url.trim();
        if !url.contains("://") {
            anyhow::bail!("podcast feed URL is missing");
        }
        match self.get(
            "createPodcastChannel.view",
            &format!("url={}", urlencoding::encode(url)),
        ) {
            Ok(_) => {
                let _ = self.refresh_podcasts();
                Ok(())
            }
            Err(err) => {
                let msg = err.to_string().to_ascii_lowercase();
                if msg.contains("exist") || msg.contains("already") {
                    let _ = self.refresh_podcasts();
                    Ok(())
                } else {
                    Err(err)
                }
            }
        }
    }

    fn refresh_podcasts(&self) -> Result<()> {
        self.get("refreshPodcasts.view", "")?;
        Ok(())
    }

    fn radio_stations(&self) -> Result<Vec<RadioStation>> {
        let v = self.get("getInternetRadioStations.view", "")?;
        let arr = json_vec(v.pointer("/subsonic-response/internetRadioStations/internetRadioStation"));
        Ok(arr
            .iter()
            .map(|s| RadioStation {
                id: s.get("id").and_then(|v| v.as_str()).unwrap_or("").into(),
                name: s.get("name").and_then(|v| v.as_str()).unwrap_or("Station").into(),
                stream_url: s
                    .get("streamUrl")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .into(),
                homepage: s
                    .get("homePageUrl")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
            })
            .collect())
    }

    fn stream_url(&self, track: &Track, mode: TranscodeMode) -> Result<String> {
        let url = match mode {
            TranscodeMode::Direct => self.stream(&track.id, None),
            TranscodeMode::Auto => {
                // Prefer a known stream URL; fall back to Direct when history/resume
                // only has a track id (empty stream_url).
                if track.stream_url.contains("://") {
                    track.stream_url.clone()
                } else {
                    self.stream(&track.id, None)
                }
            }
            TranscodeMode::Transcode => self.stream(&track.id, Some(192)),
        };
        Ok(url)
    }

    fn item_cover_url(&self, item_id: &str) -> Option<String> {
        self.cover(item_id)
    }

    fn lyrics(&self, track_id: &str) -> Result<Option<String>> {
        if let Ok(v) = self.get("getLyrics.view", &format!("id={}", urlencoding::encode(track_id)))
        {
            if let Some(text) = v
                .pointer("/subsonic-response/lyrics/value")
                .and_then(|x| x.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                return Ok(Some(text.to_string()));
            }
        }
        // Older servers only accept artist + title.
        let song = self
            .get("getSong.view", &format!("id={}", urlencoding::encode(track_id)))
            .ok();
        let artist = song
            .as_ref()
            .and_then(|v| v.pointer("/subsonic-response/song/artist").and_then(|x| x.as_str()))
            .unwrap_or("");
        let title = song
            .as_ref()
            .and_then(|v| v.pointer("/subsonic-response/song/title").and_then(|x| x.as_str()))
            .unwrap_or("");
        if artist.is_empty() || title.is_empty() {
            return Ok(None);
        }
        let v = self.get(
            "getLyrics.view",
            &format!(
                "artist={}&title={}",
                urlencoding::encode(artist),
                urlencoding::encode(title)
            ),
        )?;
        Ok(v.pointer("/subsonic-response/lyrics/value")
            .and_then(|x| x.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string()))
    }

    fn scrobble(&self, track_id: &str, submission: bool) -> Result<()> {
        self.get(
            "scrobble.view",
            &format!(
                "id={}&submission={}",
                urlencoding::encode(track_id),
                if submission { "true" } else { "false" }
            ),
        )?;
        Ok(())
    }

    fn set_favorite(&self, track_id: &str, liked: bool) -> Result<()> {
        let method = if liked {
            "star.view"
        } else {
            "unstar.view"
        };
        self.get(method, &format!("id={}", urlencoding::encode(track_id)))?;
        Ok(())
    }

    fn report_progress(&self, track_id: &str, _position: u64, _is_paused: bool) -> Result<()> {
        self.scrobble(track_id, false)
    }

    fn upload_library_file(&self, path: &std::path::Path, relative: &std::path::Path) -> Result<()> {
        let root = crate::history::History::open()
            .ok()
            .and_then(|h| h.get_setting("subsonic_ingest_path"))
            .map(std::path::PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| {
                dirs::data_dir()
                    .unwrap_or_else(|| std::path::PathBuf::from("."))
                    .join("neighbourhood-music")
                    .join("subsonic-inbox")
            });
        let dest = root.join(relative);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(path, &dest)
            .with_context(|| format!("copy {} → {}", path.display(), dest.display()))?;
        // Best-effort scan trigger (Navidrome/OpenSubsonic may ignore).
        let _ = self.get("startScan", "");
        tracing::info!(path = %dest.display(), "uploaded to Subsonic ingest path");
        Ok(())
    }
}

/// `getGenres` response to genres, sorted by name; the Subsonic genre name is its id.
fn parse_genres(v: &Value) -> Vec<Genre> {
    let mut g: Vec<Genre> = json_vec(v.pointer("/subsonic-response/genres/genre"))
        .iter()
        .filter_map(|x| {
            let name = x.get("value").and_then(|v| v.as_str())?.trim();
            (!name.is_empty()).then(|| Genre { id: name.into(), name: name.into(), album_count: x.get("albumCount").and_then(|v| v.as_u64()).map(|n| n as u32), song_count: x.get("songCount").and_then(|v| v.as_u64()).map(|n| n as u32), cover_url: None })
        })
        .collect();
    g.sort_by_key(|x| x.name.to_lowercase());
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_client_to_older_server_and_json_vec_accepts_and_parses_genres_sorted_and_version_order() {
        // Merged from `clamps_client_to_older_server_and_json_vec_accepts_one_object_or_many` and `parses_genres_sorted_and_version_order`; each runs in its own closure.
        (|| {
        // Merged from `clamps_client_to_older_server` and `json_vec_accepts_one_object_or_many`; each runs in its own closure.
        (|| {
        assert_eq!(SubsonicBackend::clamp_to_server("1.14.0"), "1.14.0");
        assert_eq!(SubsonicBackend::clamp_to_server("1.15.0"), "1.15.0");
        assert_eq!(SubsonicBackend::clamp_to_server("1.12.0"), "1.12.0");
    })();
        (|| {
        let many = serde_json::json!([{"id": "1"}, {"id": "2"}]);
        assert_eq!(json_vec(Some(&many)).len(), 2);
        let one = serde_json::json!({"id": "1", "name": "Only"});
        assert_eq!(json_vec(Some(&one)).len(), 1);
        assert!(json_vec(None).is_empty());
        assert!(json_vec(Some(&serde_json::json!(null))).is_empty());
    })();
    })();
        (|| {
        // Merged from `parses_genres_sorted` and `version_order`; each runs in its own closure.
        (|| {
        let v = serde_json::json!({"subsonic-response":{"genres":{"genre":[{"value":"rock","albumCount":3,"songCount":30},{"value":"Blues"},{"value":""}]}}});
        let g = parse_genres(&v);
        assert_eq!(g.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Blues", "rock"]);
        assert_eq!(g[1].album_count, Some(3));
        assert!(parse_genres(&serde_json::json!({"subsonic-response":{"genres":{}}})).is_empty());
    })();
        (|| {
        assert!(SubsonicBackend::version_cmp("1.16.1", "1.14.0") > 0);
        assert!(SubsonicBackend::version_cmp("1.13.0", "1.16.1") < 0);
        assert_eq!(SubsonicBackend::version_cmp("1.15.0", "1.15.9"), 0);
    })();
    })();
    }
}

/// The composer of a song from a Subsonic reply: the plain `composer` field, OpenSubsonic's `displayComposer`, or the names of
/// the `contributors` whose role is composer (joined with ", "). `None` when the server reports none.
pub fn composer_of(t: &Value) -> Option<String> {
    let clean = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
    if let Some(c) = t.get("displayComposer").and_then(|v| v.as_str()).and_then(clean) {
        return Some(c);
    }
    if let Some(c) = t.get("composer").and_then(|v| v.as_str()).and_then(clean) {
        return Some(c);
    }
    let names: Vec<String> = t
        .get("contributors")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter(|c| c.get("role").and_then(|r| r.as_str()).is_some_and(|r| r.eq_ignore_ascii_case("composer"))).filter_map(|c| c.get("artist").and_then(|a| a.get("name")).and_then(|n| n.as_str()).and_then(clean)).collect())
        .unwrap_or_default();
    (!names.is_empty()).then(|| names.join(", "))
}

#[cfg(test)]
mod composer_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_composer_is_read_from_opensubsonic_or_plain_fields_and_absent_when_the_server_has_none() {
        assert_eq!(composer_of(&json!({"displayComposer": "Ludwig van Beethoven"})).as_deref(), Some("Ludwig van Beethoven"));
        assert_eq!(composer_of(&json!({"composer": " J. S. Bach "})).as_deref(), Some("J. S. Bach"));
        assert_eq!(composer_of(&json!({"contributors": [{"role": "performer", "artist": {"name": "Karajan"}}, {"role": "Composer", "artist": {"name": "Mozart"}}, {"role": "composer", "artist": {"name": "Salieri"}}]})).as_deref(), Some("Mozart, Salieri"));
        // What the connected server (plain Subsonic, a rock library) actually sends: no composer at all.
        assert_eq!(composer_of(&json!({"title": "Roll Over Beethoven", "artist": "The Beatles", "genre": "Pop Rock"})), None);
        assert_eq!(composer_of(&json!({"displayComposer": "  "})), None);
    }
}

// ------------------------------------------------------------------------------------------ write-back (S100) ---

/// A saved resume point (Subsonic bookmark).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    pub entry_id: String,
    pub title: String,
    pub position_ms: u64,
    pub comment: String,
    /// Unix milliseconds the bookmark was last changed, when the server says.
    pub changed_ms: Option<i64>,
}

/// The saved play queue (shared between the household's players).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayQueue {
    pub ids: Vec<String>,
    pub current: Option<String>,
    pub position_ms: u64,
    pub changed_by: String,
}

/// `id=<id>&rating=<0-5>`: 0 removes the rating, anything over 5 is 5.
pub fn rating_query(id: &str, rating: u8) -> String {
    format!("id={}&rating={}", urlencoding::encode(id), rating.min(5))
}

/// `id=<id>&position=<ms>[&comment=<text>]`.
pub fn bookmark_query(id: &str, position_ms: u64, comment: &str) -> String {
    let mut q = format!("id={}&position={position_ms}", urlencoding::encode(id));
    if !comment.is_empty() {
        q.push_str(&format!("&comment={}", urlencoding::encode(comment)));
    }
    q
}

/// `id=..&id=..&current=<id>&position=<ms>`: the whole queue, in order.
pub fn play_queue_query(ids: &[String], current: Option<&str>, position_ms: u64) -> String {
    let mut q: Vec<String> = ids.iter().map(|i| format!("id={}", urlencoding::encode(i))).collect();
    if let Some(c) = current {
        q.push(format!("current={}", urlencoding::encode(c)));
    }
    q.push(format!("position={position_ms}"));
    q.join("&")
}

/// `id=<song>&time=<unix ms>&submission=<bool>`: a play that happened at `time_ms`.
pub fn scrobble_query(id: &str, time_ms: i64, submission: bool) -> String {
    format!("id={}&time={time_ms}&submission={submission}", urlencoding::encode(id))
}

fn json_millis(v: Option<&Value>) -> Option<i64> {
    let v = v?;
    v.as_i64().or_else(|| v.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp_millis()))
}

/// The bookmarks in a `getBookmarks` response.
pub fn parse_bookmarks(v: &Value) -> Vec<Bookmark> {
    json_vec(v.pointer("/subsonic-response/bookmarks/bookmark"))
        .iter()
        .filter_map(|b| {
            let entry = b.get("entry")?;
            Some(Bookmark {
                entry_id: json_id_value(entry.get("id"))?,
                title: entry.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string(),
                position_ms: b.get("position").and_then(|p| p.as_u64()).unwrap_or(0),
                comment: b.get("comment").and_then(|c| c.as_str()).unwrap_or("").to_string(),
                changed_ms: json_millis(b.get("changed")),
            })
        })
        .collect()
}

/// The queue in a `getPlayQueue` response (None when nothing is saved).
pub fn parse_play_queue(v: &Value) -> Option<PlayQueue> {
    let q = v.pointer("/subsonic-response/playQueue")?;
    let ids: Vec<String> = json_vec(q.get("entry")).iter().filter_map(|e| json_id_value(e.get("id"))).collect();
    if ids.is_empty() {
        return None;
    }
    Some(PlayQueue {
        ids,
        current: json_id_value(q.get("current")),
        position_ms: q.get("position").and_then(|p| p.as_u64()).unwrap_or(0),
        changed_by: q.get("changedBy").and_then(|c| c.as_str()).unwrap_or("").to_string(),
    })
}

impl SubsonicBackend {
    /// The star rating (1-5) the user gave a song, if any.
    pub fn song_rating(&self, id: &str) -> Result<Option<u8>> {
        let v = self.get("getSong.view", &format!("id={}", urlencoding::encode(id)))?;
        Ok(v.pointer("/subsonic-response/song/userRating").and_then(|r| r.as_u64()).filter(|r| (1..=5).contains(r)).map(|r| r as u8))
    }

    /// The saved play queue with its songs in full (blocking): the songs, which one is current, where in it (ms) and who saved it.
    pub fn play_queue_tracks(&self) -> Result<Option<(Vec<Track>, Option<String>, u64, String)>> {
        let v = self.get("getPlayQueue.view", "")?;
        let Some(q) = v.pointer("/subsonic-response/playQueue") else { return Ok(None) };
        let tracks: Vec<Track> = json_vec(q.get("entry")).iter().map(|e| self.parse_track(e)).collect();
        if tracks.is_empty() {
            return Ok(None);
        }
        Ok(Some((tracks, json_id_value(q.get("current")), q.get("position").and_then(|p| p.as_u64()).unwrap_or(0), q.get("changedBy").and_then(|c| c.as_str()).unwrap_or("").to_string())))
    }

    /// The songs that are starred (liked).
    pub fn starred_song_ids(&self) -> Result<Vec<String>> {
        Ok(starred_songs(&self.get("getStarred2.view", "")?))
    }

    /// A play that happened at `time_ms` (unix milliseconds): counts it and puts it in "recently played".
    pub fn scrobble_at(&self, track_id: &str, time_ms: i64, submission: bool) -> Result<()> {
        self.get("scrobble.view", &scrobble_query(track_id, time_ms, submission))?;
        Ok(())
    }

    /// A star rating, 1-5 (0 clears it).
    pub fn set_rating(&self, id: &str, rating: u8) -> Result<()> {
        self.get("setRating.view", &rating_query(id, rating))?;
        Ok(())
    }

    /// Save a resume point (replaces the bookmark for that item).
    pub fn create_bookmark(&self, id: &str, position_ms: u64, comment: &str) -> Result<()> {
        self.get("createBookmark.view", &bookmark_query(id, position_ms, comment))?;
        Ok(())
    }

    pub fn bookmarks(&self) -> Result<Vec<Bookmark>> {
        Ok(parse_bookmarks(&self.get("getBookmarks.view", "")?))
    }

    pub fn delete_bookmark(&self, id: &str) -> Result<()> {
        self.get("deleteBookmark.view", &format!("id={}", urlencoding::encode(id)))?;
        Ok(())
    }

    /// Every episode the server holds, with what the sweep needs: id, download status, publish time (unix seconds, 0 if unknown).
    pub fn podcast_episode_states(&self) -> Result<Vec<ServerEpisode>> {
        let v = self.get("getPodcasts.view", "includeEpisodes=true")?;
        let mut out = Vec::new();
        for ch in json_vec(v.pointer("/subsonic-response/podcasts/channel")) {
            for e in json_vec(ch.get("episode")) {
                let Some(id) = json_id_value(e.get("id")).filter(|i| !i.is_empty()) else { continue };
                let published = e.get("publishDate").and_then(|v| v.as_str()).and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp()).unwrap_or(0);
                out.push(ServerEpisode {
                    stream_id: json_id_value(e.get("streamId")).unwrap_or_default(),
                    status: e.get("status").and_then(|v| v.as_str()).unwrap_or("").to_ascii_lowercase(),
                    id,
                    published,
                });
            }
        }
        Ok(out)
    }

    /// Ask the server to download an episode it has only listed.
    pub fn download_podcast_episode(&self, id: &str) -> Result<()> {
        self.get("downloadPodcastEpisode.view", &format!("id={}", urlencoding::encode(id)))?;
        Ok(())
    }

    /// Remove an episode (and its downloaded file) from the server.
    pub fn delete_podcast_episode(&self, id: &str) -> Result<()> {
        self.get("deletePodcastEpisode.view", &format!("id={}", urlencoding::encode(id)))?;
        Ok(())
    }

    /// A playlist from a list of song ids.
    pub fn create_playlist(&self, name: &str, song_ids: &[String]) -> Result<()> {
        let mut q = format!("name={}", urlencoding::encode(name));
        for id in song_ids {
            q.push_str(&format!("&songId={}", urlencoding::encode(id)));
        }
        self.get("createPlaylist.view", &q)?;
        Ok(())
    }

    /// Remove a playlist (used to clean up after tests).
    pub fn delete_playlist(&self, id: &str) -> Result<()> {
        self.get("deletePlaylist.view", &format!("id={}", urlencoding::encode(id)))?;
        Ok(())
    }

    /// Remove an internet radio station (used to clean up after tests).
    pub fn delete_radio_station(&self, id: &str) -> Result<()> {
        self.get("deleteInternetRadioStation.view", &format!("id={}", urlencoding::encode(id)))?;
        Ok(())
    }

    /// An internet radio station on the server.
    pub fn create_radio_station(&self, stream_url: &str, name: &str, homepage: &str) -> Result<()> {
        let mut q = format!("streamUrl={}&name={}", urlencoding::encode(stream_url), urlencoding::encode(name));
        if !homepage.is_empty() {
            q.push_str(&format!("&homepageUrl={}", urlencoding::encode(homepage)));
        }
        self.get("createInternetRadioStation.view", &q)?;
        Ok(())
    }

    /// Save the play queue (the whole list, which one is current and where in it).
    pub fn save_play_queue(&self, ids: &[String], current: Option<&str>, position_ms: u64) -> Result<()> {
        self.get("savePlayQueue.view", &play_queue_query(ids, current, position_ms))?;
        Ok(())
    }

    pub fn play_queue(&self) -> Result<Option<PlayQueue>> {
        Ok(parse_play_queue(&self.get("getPlayQueue.view", "")?))
    }
}

#[cfg(test)]
mod writeback_tests {
    use super::*;

    #[test]
    fn the_write_calls_build_the_queries_the_api_wants() {
        assert_eq!(rating_query("a b", 9), "id=a%20b&rating=5", "ids are encoded and a rating tops out at 5");
        assert_eq!(rating_query("7", 0), "id=7&rating=0");
        assert_eq!(bookmark_query("42", 90_500, ""), "id=42&position=90500");
        assert_eq!(bookmark_query("42", 1, "ep 3"), "id=42&position=1&comment=ep%203");
        assert_eq!(play_queue_query(&["1".into(), "2".into()], Some("2"), 5000), "id=1&id=2&current=2&position=5000");
        assert_eq!(play_queue_query(&[], None, 0), "position=0");
        assert_eq!(scrobble_query("9", 1_700_000_000_000, true), "id=9&time=1700000000000&submission=true");
    }

    #[test]
    fn bookmarks_and_the_play_queue_are_read_whether_the_server_sends_one_item_or_many() {
        let many = serde_json::json!({"subsonic-response": {"status": "ok", "bookmarks": {"bookmark": [
            {"position": 61000, "comment": "x", "changed": "2026-12-05T10:00:00Z", "entry": {"id": "5", "title": "Episode"}},
            {"position": 5, "entry": {"id": 6, "title": "Song"}}]}}});
        let b = parse_bookmarks(&many);
        assert_eq!((b.len(), b[0].entry_id.as_str(), b[0].position_ms, b[1].entry_id.as_str()), (2, "5", 61000, "6"));
        assert!(b[0].changed_ms.is_some() && b[1].changed_ms.is_none());
        let one = serde_json::json!({"subsonic-response": {"status": "ok", "bookmarks": {"bookmark": {"position": 9, "entry": {"id": "1", "title": "T"}}}}});
        assert_eq!(parse_bookmarks(&one).len(), 1);
        assert!(parse_bookmarks(&serde_json::json!({"subsonic-response": {"status": "ok"}})).is_empty());

        let q = serde_json::json!({"subsonic-response": {"status": "ok", "playQueue": {"current": "2", "position": 4000, "changedBy": "tv", "entry": [{"id": "1"}, {"id": "2"}]}}});
        assert_eq!(parse_play_queue(&q), Some(PlayQueue { ids: vec!["1".into(), "2".into()], current: Some("2".into()), position_ms: 4000, changed_by: "tv".into() }));
        assert_eq!(parse_play_queue(&serde_json::json!({"subsonic-response": {"status": "ok"}})), None, "nothing saved");
    }
}

/// The ids of the songs in a `getStarred2` reply.
pub fn starred_songs(v: &Value) -> Vec<String> {
    json_vec(v.pointer("/subsonic-response/starred2/song")).iter().filter_map(|s| json_id_value(s.get("id"))).collect()
}

/// One podcast episode as the server lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerEpisode {
    pub id: String,
    pub stream_id: String,
    pub status: String,
    pub published: i64,
}
