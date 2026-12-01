use super::MediaBackend;
use crate::model::*;
use anyhow::{bail, Context, Result};
use mde_media_core::jellyfin::{Client, ClientInfo};
use serde_json::{json, Value};
use std::time::Duration;
/// `/MusicGenres` response to genres (items without a name are dropped).
/// `cover` builds an image URL for an item id; it is used only for genres that carry a Primary image tag.
fn parse_genres(v: &Value, cover: &dyn Fn(&str) -> Option<String>) -> Vec<Genre> {
    v.get("Items")
        .and_then(|i| i.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|it| {
                    let name = it.get("Name")?.as_str()?.trim();
                    let id = it.get("Id")?.as_str()?;
                    (!name.is_empty()).then(|| Genre { id: id.into(), name: name.into(), album_count: it.get("AlbumCount").and_then(|v| v.as_u64()).map(|n| n as u32), song_count: it.get("SongCount").and_then(|v| v.as_u64()).map(|n| n as u32), cover_url: it.get("ImageTags").and_then(|t| t.get("Primary")).and_then(|t| t.as_str()).filter(|t| !t.is_empty()).and_then(|_| cover(id)) })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub struct JellyfinBackend {
    name: String,
    client: Client,
}

impl JellyfinBackend {
    pub fn connect(server: &ServerTarget) -> Result<Self> {
        let device_id = format!("mde-music-{}", hostname::get().unwrap_or_default().to_string_lossy());
        let mut client = Client::new(&server.base_url, ClientInfo::new("NeighbourhoodMusic", &device_id))
            .timeout(Duration::from_secs(30));

        // A password with no username is an API token: try it, else sign in by name/password.
        let is_token_only = !server.password.is_empty() && server.username.is_empty();
        let token_ok = is_token_only
            && client.use_api_key(&server.password).is_ok()
            && !client.user_id().is_empty();
        if !token_ok {
            client.authenticate_by_name(&server.username, &server.password)?;
        }
        Ok(Self { name: server.name.clone(), client })
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.client.get(path)
    }

    fn post_json(&self, path: &str, body: Value) -> Result<Value> {
        self.client.post_json(path, body)
    }

    fn post_empty(&self, path: &str) -> Result<()> {
        self.client.post_empty(path)
    }

    fn cover(&self, id: &str) -> Option<String> {
        if id.is_empty() {
            return None;
        }
        Some(format!(
            "{}/Items/{id}/Images/Primary?api_key={}&maxHeight=400",
            self.client.base(), self.client.token()
        ))
    }

    fn stream_direct(&self, id: &str) -> String {
        format!(
            "{}/Audio/{id}/stream?static=true&api_key={}",
            self.client.base(), self.client.token()
        )
    }

    fn stream_transcode(&self, id: &str) -> String {
        format!(
            "{}/Audio/{id}/universal?UserId={}&DeviceId={}&MaxStreamingBitrate=192000&Container=mp3&TranscodingContainer=mp3&api_key={}",
            self.client.base(), self.client.user_id(), self.client.device_id(), self.client.token()
        )
    }

    fn parse_track(&self, it: &Value) -> Track {
        let id = it.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let artists = it
            .get("Artists")
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        Track {
            title: it.get("Name").and_then(|v| v.as_str()).unwrap_or("Track").into(),
            artist: artists,
            artist_id: it
                .pointer("/ArtistItems/0/Id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            album: it
                .get("Album")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .into(),
            album_id: it
                .get("AlbumId")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            duration_secs: it
                .get("RunTimeTicks")
                .and_then(|v| v.as_u64())
                .map(|t| t / 10_000_000),
            track_num: it
                .get("IndexNumber")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32),
            cover_url: self.cover(it.get("AlbumId").and_then(|v| v.as_str()).unwrap_or(&id)),
            stream_url: self.stream_direct(&id),
            content_type: it
                .pointer("/MediaSources/0/Container")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            bit_rate: it
                .pointer("/MediaSources/0/Bitrate")
                .and_then(|v| v.as_u64())
                .map(|n| (n / 1000) as u32),
            sample_rate: it
                .pointer("/MediaStreams/0/SampleRate")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32),
            format: it
                .pointer("/MediaSources/0/Container")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            liked: it
                .pointer("/UserData/IsFavorite")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            source: SourceKind::Server,
            composer: it.get("Composers").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|c| c.as_str()).collect::<Vec<_>>().join(", ")).filter(|c| !c.is_empty()),
            video_url: None,
            year: it.get("ProductionYear").and_then(|v| v.as_u64()).filter(|y| *y >= 1000).map(|y| y as u32),
            genre: it.get("Genres").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|g| g.as_str()).map(String::from),
            id,
        }
    }

    fn parse_album(&self, it: &Value) -> Album {
        let id = it.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        Album {
            name: it.get("Name").and_then(|v| v.as_str()).unwrap_or("Album").into(),
            artist: it
                .get("AlbumArtist")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .into(),
            artist_id: it
                .pointer("/AlbumArtists/0/Id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            year: it
                .get("ProductionYear")
                .and_then(|v| v.as_i64())
                .map(|y| y as i32),
            cover_url: self.cover(&id),
            track_count: it
                .get("ChildCount")
                .and_then(|v| v.as_u64())
                .map(|n| n as u32),
            source: SourceKind::Server,
            alt_ids: Vec::new(),
            id,
        }
    }

    fn items(&self, query: &str) -> Result<Vec<Value>> {
        self.client.items(query)
    }

    /// Walk `StartIndex` until `TotalRecordCount` is covered.
    fn items_paged(&self, query: &str) -> Result<Vec<Value>> {
        self.client.items_paged(query)
    }
}

impl MediaBackend for JellyfinBackend {
    fn cover_for(&self, id: &str) -> Option<String> {
        self.cover(id)
    }

    fn kind(&self) -> BackendKind {
        BackendKind::Jellyfin
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn ping(&self) -> Result<()> {
        self.get("/System/Info/Public")?;
        Ok(())
    }

    fn home_shelves(&self) -> Result<Vec<HomeShelf>> {
        let mut shelves = Vec::new();
        let specs = [
            ("latest", "Recently added", "IncludeItemTypes=MusicAlbum&SortBy=DateCreated&SortOrder=Descending&Limit=20&Recursive=true"),
            ("played", "Recently played", "IncludeItemTypes=Audio&SortBy=DatePlayed&SortOrder=Descending&Limit=30&Recursive=true&Filters=IsPlayed"),
            ("freq", "Heavy rotation", "IncludeItemTypes=Audio&SortBy=PlayCount&SortOrder=Descending&Limit=30&Recursive=true"),
            ("fav", "Liked songs", "IncludeItemTypes=Audio&Filters=IsFavorite&Limit=50&Recursive=true"),
        ];
        for (id, title, q) in specs {
            if let Ok(items) = self.items(q) {
                if id == "latest" {
                    let albums: Vec<_> = items.iter().map(|i| self.parse_album(i)).collect();
                    if !albums.is_empty() {
                        shelves.push(HomeShelf {
                            id: id.into(),
                            title: title.into(),
                            albums,
                            ..Default::default()
                        });
                    }
                } else {
                    let tracks: Vec<_> = items.iter().map(|i| self.parse_track(i)).collect();
                    if !tracks.is_empty() {
                        shelves.push(HomeShelf {
                            id: id.into(),
                            title: title.into(),
                            tracks,
                            ..Default::default()
                        });
                    }
                }
            }
        }
        Ok(shelves)
    }

    fn songs(&self, limit: usize) -> Result<Vec<Track>> {
        Ok(self.items(&format!("IncludeItemTypes=Audio&Recursive=true&SortBy=SortName&SortOrder=Ascending&Limit={limit}"))?.iter().map(|it| self.parse_track(it)).collect())
    }

    fn search(&self, query: &str) -> Result<SearchResults> {
        let q = urlencoding::encode(query);
        let artists = self
            .items(&format!(
                "SearchTerm={q}&IncludeItemTypes=MusicArtist&Recursive=true&Limit=25"
            ))?
            .iter()
            .map(|it| {
                let id = it.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                Artist {
                    name: it.get("Name").and_then(|v| v.as_str()).unwrap_or("").into(),
                    cover_url: self.cover(&id),
                    album_count: None,
                    id,
                }
            })
            .collect();
        let albums = self
            .items(&format!(
                "SearchTerm={q}&IncludeItemTypes=MusicAlbum&Recursive=true&Limit=25"
            ))?
            .iter()
            .map(|it| self.parse_album(it))
            .collect();
        let tracks = self
            .items(&format!(
                "SearchTerm={q}&IncludeItemTypes=Audio&Recursive=true&Limit=50"
            ))?
            .iter()
            .map(|it| self.parse_track(it))
            .collect();
        let playlists = self
            .items(&format!(
                "SearchTerm={q}&IncludeItemTypes=Playlist&Recursive=true&Limit=20"
            ))?
            .iter()
            .map(|it| Playlist {
                id: it.get("Id").and_then(|v| v.as_str()).unwrap_or("").into(),
                name: it.get("Name").and_then(|v| v.as_str()).unwrap_or("").into(),
                song_count: it.get("ChildCount").and_then(|v| v.as_u64()).map(|n| n as u32),
                cover_url: self.cover(it.get("Id").and_then(|v| v.as_str()).unwrap_or("")),
                ..Default::default()
            })
            .collect();
        Ok(SearchResults {
            artists,
            albums,
            tracks,
            playlists,
        })
    }

    fn artists(&self) -> Result<Vec<Artist>> {
        Ok(self
            .items_paged("IncludeItemTypes=MusicArtist&Recursive=true&SortBy=SortName")?
            .iter()
            .map(|it| {
                let id = it.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                Artist {
                    name: it.get("Name").and_then(|v| v.as_str()).unwrap_or("").into(),
                    cover_url: self.cover(&id),
                    album_count: it.get("AlbumCount").and_then(|v| v.as_u64()).map(|n| n as u32),
                    id,
                }
            })
            .collect())
    }

    fn albums(&self) -> Result<Vec<Album>> {
        Ok(self
            .items_paged("IncludeItemTypes=MusicAlbum&Recursive=true&SortBy=SortName")?
            .iter()
            .map(|it| self.parse_album(it))
            .collect())
    }

    fn artist_albums(&self, artist_id: &str) -> Result<Vec<Album>> {
        Ok(self
            .items(&format!(
                "ArtistIds={artist_id}&IncludeItemTypes=MusicAlbum&Recursive=true&SortBy=ProductionYear"
            ))?
            .iter()
            .map(|it| self.parse_album(it))
            .collect())
    }

    fn album_tracks(&self, album_id: &str) -> Result<Vec<Track>> {
        let path = format!(
            "/Users/{}/Items?ParentId={album_id}&IncludeItemTypes=Audio&SortBy=IndexNumber",
            self.client.user_id()
        );
        let v = self.get(&path)?;
        Ok(v.get("Items")
            .and_then(|i| i.as_array())
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|it| self.parse_track(it))
            .collect())
    }

    fn genres(&self) -> Result<Vec<Genre>> {
        let v = self.get(&format!("/MusicGenres?UserId={}&SortBy=SortName&SortOrder=Ascending", self.client.user_id()))?;
        Ok(parse_genres(&v, &|id| self.cover(id)))
    }

    fn genre_albums(&self, genre_id: &str) -> Result<Vec<Album>> {
        Ok(self
            .items_paged(&format!("GenreIds={genre_id}&IncludeItemTypes=MusicAlbum&Recursive=true&SortBy=SortName"))?
            .iter()
            .map(|it| self.parse_album(it))
            .collect())
    }

    fn playlists(&self) -> Result<Vec<Playlist>> {
        Ok(self
            .items("IncludeItemTypes=Playlist&Recursive=true&SortBy=SortName")?
            .iter()
            .map(|it| {
                let id = it.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                Playlist {
                    name: it.get("Name").and_then(|v| v.as_str()).unwrap_or("").into(),
                    song_count: it.get("ChildCount").and_then(|v| v.as_u64()).map(|n| n as u32),
                    cover_url: self.cover(&id),
                    revision: it
                        .get("DateLastMediaAdded")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    id,
                    ..Default::default()
                }
            })
            .collect())
    }

    fn playlist_tracks(&self, playlist_id: &str) -> Result<Vec<Track>> {
        let path = format!("/Playlists/{playlist_id}/Items?UserId={}", self.client.user_id());
        let v = self.get(&path)?;
        Ok(v.get("Items")
            .and_then(|i| i.as_array())
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|it| self.parse_track(it))
            .collect())
    }

    fn create_playlist(&self, name: &str) -> Result<Playlist> {
        let v = self.post_json(
            &format!("/Playlists?Name={}&UserId={}", urlencoding::encode(name), self.client.user_id()),
            json!({}),
        )?;
        let id = v.get("Id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        Ok(Playlist {
            id,
            name: name.into(),
            ..Default::default()
        })
    }

    fn update_playlist(&self, playlist_id: &str, name: &str, track_ids: &[String]) -> Result<()> {
        let _ = name;
        // Replace items: clear then add
        let ids = track_ids.join(",");
        self.post_empty(&format!(
            "/Playlists/{playlist_id}/Items?Ids={ids}&UserId={}",
            self.client.user_id()
        ))?;
        Ok(())
    }

    fn delete_playlist(&self, playlist_id: &str) -> Result<()> {
        self.client.delete(&format!("/Items/{playlist_id}"))
    }

    fn similar_tracks(&self, track_id: &str) -> Result<Vec<Track>> {
        let path = format!("/Items/{track_id}/Similar?Limit=50&UserId={}", self.client.user_id());
        let v = self.get(&path)?;
        Ok(v.get("Items")
            .and_then(|i| i.as_array())
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|it| self.parse_track(it))
            .collect())
    }

    fn instant_mix(&self, item_id: &str) -> Result<Vec<Track>> {
        let path = format!(
            "/Items/{item_id}/InstantMix?UserId={}&Limit=50",
            self.client.user_id()
        );
        let v = self.get(&path)?;
        Ok(v.get("Items")
            .and_then(|i| i.as_array())
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|it| self.parse_track(it))
            .collect())
    }

    fn top_tracks(&self, artist_id: Option<&str>) -> Result<Vec<Track>> {
        let mut q = "IncludeItemTypes=Audio&SortBy=PlayCount&SortOrder=Descending&Recursive=true&Limit=50".to_string();
        if let Some(aid) = artist_id {
            q.push_str(&format!("&ArtistIds={aid}"));
        }
        Ok(self.items(&q)?.iter().map(|it| self.parse_track(it)).collect())
    }

    fn made_for_you(&self) -> Result<Vec<HomeShelf>> {
        let mut shelves = Vec::new();
        // Instant mix from favorites if any
        if let Ok(favs) = self.items("IncludeItemTypes=Audio&Filters=IsFavorite&Limit=5&Recursive=true") {
            if let Some(first) = favs.first() {
                if let Some(id) = first.get("Id").and_then(|v| v.as_str()) {
                    if let Ok(tracks) = self.instant_mix(id) {
                        shelves.push(HomeShelf {
                            id: "instant-mix".into(),
                            title: "Made for you mix".into(),
                            tracks,
                            ..Default::default()
                        });
                    }
                }
            }
        }
        if let Ok(tracks) = self.top_tracks(None) {
            shelves.push(HomeShelf {
                id: "top".into(),
                title: "Your top songs".into(),
                tracks,
                ..Default::default()
            });
        }
        Ok(shelves)
    }

    fn radio_shelves(&self) -> Result<Vec<HomeShelf>> {
        let mut shelves = self.made_for_you()?;
        if let Ok(items) = self.items("IncludeItemTypes=MusicAlbum&SortBy=Random&Limit=20&Recursive=true") {
            shelves.insert(
                0,
                HomeShelf {
                    id: "radio".into(),
                    title: "Radio for you".into(),
                    albums: items.iter().map(|i| self.parse_album(i)).collect(),
                    ..Default::default()
                },
            );
        }
        Ok(shelves)
    }

    fn podcasts(&self) -> Result<Vec<Podcast>> {
        // Jellyfin: collections typed as podcasts or channels
        let items = self.items(
            "IncludeItemTypes=Folder,CollectionFolder&Recursive=false",
        )?;
        let mut out = Vec::new();
        for it in items {
            let ct = it
                .get("CollectionType")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if ct.eq_ignore_ascii_case("podcasts") || ct.eq_ignore_ascii_case("homevideos") {
                continue;
            }
            let _ = ct;
        }
        // Also search AudioBook / Podcast episode parents
        if let Ok(shows) = self.items("IncludeItemTypes=MusicArtist,Folder&SearchTerm=podcast&Recursive=true&Limit=50") {
            for it in shows {
                let id = it.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                out.push(Podcast {
                    title: it.get("Name").and_then(|v| v.as_str()).unwrap_or("Podcast").into(),
                    description: it
                        .get("Overview")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .into(),
                    cover_url: self.cover(&id),
                    episode_count: it.get("ChildCount").and_then(|v| v.as_u64()).map(|n| n as u32),
                    feed_url: None,
                    id,
                });
            }
        }
        // Prefer dedicated podcast library via views
        if let Ok(views) = self.get(&format!("/Users/{}/Views", self.client.user_id())) {
            if let Some(arr) = views.get("Items").and_then(|i| i.as_array()) {
                for v in arr {
                    let ct = v.get("CollectionType").and_then(|x| x.as_str()).unwrap_or("");
                    if ct == "podcasts" || ct == "audiobooks" {
                        let id = v.get("Id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        out.push(Podcast {
                            title: v.get("Name").and_then(|x| x.as_str()).unwrap_or("Podcasts").into(),
                            description: ct.into(),
                            cover_url: self.cover(&id),
                            episode_count: None,
                            feed_url: None,
                            id,
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    fn podcast_episodes(&self, podcast_id: &str) -> Result<Vec<PodcastEpisode>> {
        Ok(self
            .items(&format!(
                "ParentId={podcast_id}&IncludeItemTypes=Audio,AudioBook&Recursive=true&SortBy=DateCreated&SortOrder=Descending&Limit=100"
            ))?
            .iter()
            .map(|it| {
                let id = it.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                PodcastEpisode {
                    title: it.get("Name").and_then(|v| v.as_str()).unwrap_or("").into(),
                    podcast_id: podcast_id.into(),
                    duration_secs: it
                        .get("RunTimeTicks")
                        .and_then(|v| v.as_u64())
                        .map(|t| t / 10_000_000),
                    stream_url: self.stream_direct(&id),
                    cover_url: self.cover(&id),
                    published: it
                        .get("PremiereDate")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    id,
                }
            })
            .collect())
    }

    fn refresh_podcasts(&self) -> Result<()> {
        let mut refreshed = 0u32;
        if let Ok(views) = self.get(&format!("/Users/{}/Views", self.client.user_id())) {
            if let Some(arr) = views.get("Items").and_then(|items| items.as_array()) {
                for view in arr {
                    let kind = view
                        .get("CollectionType")
                        .and_then(|value| value.as_str())
                        .unwrap_or("");
                    if kind != "podcasts" {
                        continue;
                    }
                    let Some(id) = view.get("Id").and_then(|value| value.as_str()) else {
                        continue;
                    };
                    self.post_empty(&format!(
                        "/Items/{id}/Refresh?Recursive=true&MetadataRefreshMode=Default"
                    ))?;
                    refreshed += 1;
                }
            }
        }
        if refreshed == 0 {
            self.post_empty("/Library/Refresh")?;
        }
        Ok(())
    }

    fn radio_stations(&self) -> Result<Vec<RadioStation>> {
        // Live TV channels marked as radio, or internet radio items
        let mut out = Vec::new();
        if let Ok(v) = self.get("/LiveTv/Channels?IsMovie=false&IsNews=false&IsSeries=false&IsSports=false") {
            if let Some(arr) = v.get("Items").and_then(|i| i.as_array()) {
                for ch in arr {
                    if ch.get("Type").and_then(|t| t.as_str()) == Some("Radio")
                        || ch
                            .get("ChannelType")
                            .and_then(|t| t.as_str())
                            .map(|s| s.eq_ignore_ascii_case("Radio"))
                            .unwrap_or(false)
                    {
                        let id = ch.get("Id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        out.push(RadioStation {
                            name: ch.get("Name").and_then(|v| v.as_str()).unwrap_or("Radio").into(),
                            stream_url: format!(
                                "{}/LiveTv/LiveStreamFiles/{id}/stream.ts?api_key={}",
                                self.client.base(), self.client.token()
                            ),
                            homepage: None,
                            id,
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    fn stream_url(&self, track: &Track, mode: TranscodeMode) -> Result<String> {
        Ok(match mode {
            TranscodeMode::Direct => self.stream_direct(&track.id),
            TranscodeMode::Auto => {
                if track.stream_url.contains("://") {
                    track.stream_url.clone()
                } else {
                    self.stream_direct(&track.id)
                }
            }
            TranscodeMode::Transcode => self.stream_transcode(&track.id),
        })
    }

    fn item_cover_url(&self, item_id: &str) -> Option<String> {
        self.cover(item_id)
    }

    fn lyrics_synced(&self, track_id: &str) -> Result<Option<String>> {
        if let Ok(v) = self.get(&format!("/Audio/{track_id}/Lyrics")) {
            if let Some(lrc) = lrc_from_lyric_lines(&v) {
                return Ok(Some(lrc));
            }
        }
        self.lyrics(track_id)
    }

    fn lyrics(&self, track_id: &str) -> Result<Option<String>> {
        match self.get(&format!("/Audio/{track_id}/Lyrics")) {
            Ok(v) => {
                if let Some(s) = v.get("Lyrics").and_then(|l| l.as_str()) {
                    return Ok(Some(s.to_string()));
                }
                // structured lyrics
                if let Some(arr) = v.pointer("/Lyrics").and_then(|l| l.as_array()) {
                    let text = arr
                        .iter()
                        .filter_map(|line| line.get("Text").and_then(|t| t.as_str()))
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.is_empty() {
                        return Ok(Some(text));
                    }
                }
                Ok(None)
            }
            Err(_) => Ok(None),
        }
    }

    fn scrobble(&self, track_id: &str, submission: bool) -> Result<()> {
        if submission {
            self.post_empty(&format!(
                "/Users/{}/PlayedItems/{track_id}",
                self.client.user_id()
            ))?;
        } else {
            let _ = track_id;
        }
        Ok(())
    }

    fn set_favorite(&self, track_id: &str, liked: bool) -> Result<()> {
        if liked {
            self.post_empty(&format!(
                "/Users/{}/FavoriteItems/{track_id}",
                self.client.user_id()
            ))?;
        } else {
            self.client.delete(&format!(
                "/Users/{}/FavoriteItems/{track_id}",
                self.client.user_id()
            ))?;
        }
        Ok(())
    }

    fn report_progress(&self, track_id: &str, position_secs: u64, is_paused: bool) -> Result<()> {
        let ticks = position_secs * 10_000_000;
        self.post_json(
            "/Sessions/Playing/Progress",
            json!({
                "ItemId": track_id,
                "PositionTicks": ticks,
                "IsPaused": is_paused,
                "PlayMethod": "DirectStream",
            }),
        )?;
        Ok(())
    }

    fn upload_library_file(&self, path: &std::path::Path, relative: &std::path::Path) -> Result<()> {
        // Prefer configured ingest directory (Neighbourhood setting), else local staging
        // under the data dir and ask Jellyfin to refresh.
        let root = crate::history::History::open()
            .ok()
            .and_then(|h| h.get_setting("jellyfin_ingest_path"))
            .map(std::path::PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| {
                dirs::data_dir()
                    .unwrap_or_else(|| std::path::PathBuf::from("."))
                    .join("neighbourhood-music")
                    .join("jellyfin-inbox")
            });
        let dest = root.join(relative);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(path, &dest)
            .with_context(|| format!("copy {} → {}", path.display(), dest.display()))?;
        // Trigger library scan so the new file appears.
        let _ = self.post_empty("/Library/Refresh");
        tracing::info!(path = %dest.display(), "uploaded to Jellyfin ingest path");
        Ok(())
    }

    fn supports_remote_control(&self) -> bool {
        true
    }

    fn register_session(&self) -> Result<()> {
        // Capabilities ping so Jellyfin can see this client
        let _ = self.get("/Sessions");
        Ok(())
    }
}

/// Jellyfin timed lyrics (`Lyrics: [{Text, Start}]`, `Start` in 100 ns ticks) as LRC. `None` when
/// the lines carry no timings.
fn lrc_from_lyric_lines(v: &serde_json::Value) -> Option<String> {
    let arr = v.pointer("/Lyrics")?.as_array()?;
    let mut out = String::new();
    for line in arr {
        let start = line.get("Start").and_then(|s| s.as_u64())?;
        let text = line.get("Text").and_then(|t| t.as_str()).unwrap_or("");
        let cs = start / 100_000; // centiseconds
        out.push_str(&format!("[{:02}:{:02}.{:02}]{}\n", cs / 6000, (cs / 100) % 60, cs % 100, text));
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod lrc_tests {
    use super::*;

    #[test]
    fn timed_lines_become_lrc() {
        let v = serde_json::json!({"Lyrics":[{"Text":"a","Start":12_500_000u64},{"Text":"b","Start":750_000_000u64}]});
        assert_eq!(lrc_from_lyric_lines(&v).unwrap(), "[00:01.25]a\n[01:15.00]b\n");
        assert!(lrc_from_lyric_lines(&serde_json::json!({"Lyrics":[{"Text":"a"}]})).is_none());
        assert!(lrc_from_lyric_lines(&serde_json::json!({"Lyrics":"plain"})).is_none());
    }
}

#[cfg(test)]
mod genre_tests {
    use super::*;

    #[test]
    fn parses_music_genres_and_only_genres_with_a_primary_image_get_a_cover() {
        // Merged from `parses_music_genres` and `only_genres_with_a_primary_image_get_a_cover`; each runs in its own closure.
        (|| {
        let v = json!({"Items":[{"Id":"g1","Name":"Rock","AlbumCount":4},{"Id":"g2","Name":" "},{"Name":"NoId"},{"Id":"g3","Name":"Jazz","SongCount":9}]});
        let g = parse_genres(&v, &|id| Some(format!("img/{id}")));
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].id.as_str(), g[0].name.as_str(), g[0].album_count), ("g1", "Rock", Some(4)));
        assert_eq!(g[1].song_count, Some(9));
        assert!(parse_genres(&json!({}), &|_| None).is_empty());
    })();
        (|| {
        let v = json!({"Items":[{"Id":"g1","Name":"Rock","ImageTags":{"Primary":"abc"}},{"Id":"g2","Name":"Jazz","ImageTags":{}},{"Id":"g3","Name":"Folk"},{"Id":"g4","Name":"Soul","ImageTags":{"Primary":""}}]});
        let g = parse_genres(&v, &|id| Some(format!("img/{id}")));
        assert_eq!(g[0].cover_url.as_deref(), Some("img/g1"));
        assert!(g[1].cover_url.is_none() && g[2].cover_url.is_none() && g[3].cover_url.is_none(), "no tag, no picture: never a broken tile image");
    })();
    }
}
