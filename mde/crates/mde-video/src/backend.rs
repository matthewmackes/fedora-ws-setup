//! Video backend trait (W710) and the Jellyfin implementation.

use crate::model::*;
use anyhow::{bail, Context, Result};
use mde_media_core::jellyfin::Client;
use mde_media_core::model::TranscodeMode;
use serde_json::{json, Value};

/// How a playback is requested.
#[derive(Debug, Clone)]
pub struct PlayOpts {
    pub mode: TranscodeMode,
    /// Bits/s cap, 0 = server default.
    pub max_bitrate: u64,
    pub start_secs: u64,
    pub audio_index: Option<i32>,
    pub subtitle_index: Option<i32>,
}

impl Default for PlayOpts {
    fn default() -> Self {
        Self { mode: TranscodeMode::Auto, max_bitrate: 0, start_secs: 0, audio_index: None, subtitle_index: None }
    }
}

/// An in-progress playback, for progress reporting.
#[derive(Debug, Clone)]
pub struct PlaySession {
    pub item_id: String,
    pub media_source_id: String,
    pub play_session_id: String,
    pub method: PlayMethod,
}

pub trait VideoBackend: Send + Sync {
    fn id(&self) -> &str;
    fn libraries(&self) -> Result<Vec<Library>>;
    fn items(&self, q: &ItemQuery) -> Result<Page<Item>>;
    fn item(&self, id: &str) -> Result<Item>;
    fn seasons(&self, series_id: &str) -> Result<Vec<Item>>;
    fn episodes(&self, series_id: &str, season_id: Option<&str>) -> Result<Vec<Item>>;
    fn next_up(&self, limit: u64) -> Result<Vec<Item>>;
    fn resume(&self, limit: u64) -> Result<Vec<Item>>;
    fn latest(&self, library_id: &str, limit: u64) -> Result<Vec<Item>>;
    fn similar(&self, id: &str, limit: u64) -> Result<Vec<Item>>;
    fn search(&self, term: &str, limit: u64) -> Result<Vec<Item>>;
    fn playback_info(&self, id: &str, profile: &Value, opts: &PlayOpts) -> Result<PlaybackPlan>;
    fn report_start(&self, s: &PlaySession, position_secs: u64) -> Result<()>;
    fn report_progress(&self, s: &PlaySession, position_secs: u64, paused: bool) -> Result<()>;
    fn report_stop(&self, s: &PlaySession, position_secs: u64) -> Result<()>;
    fn set_watched(&self, id: &str, watched: bool) -> Result<()>;
    fn set_favourite(&self, id: &str, fav: bool) -> Result<()>;
    fn segments(&self, id: &str) -> Result<Vec<Segment>>;
    /// Image URL (Primary, Backdrop, Logo, Thumb, Banner) at a max height.
    fn image_url(&self, item_id: &str, kind: &str, index: u32, max_height: u32) -> Option<String>;
}

const TICKS: u64 = 10_000_000;

/// Fields requested for list/detail views.
const FIELDS: &str = "Overview,Genres,Studios,People,ProviderIds,MediaSources,DateCreated,ChildCount,ImageBlurHashes,OfficialRating,CommunityRating,Trickplay";

// ----------------------------------------------------------------- mapping ---

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// Parse an ISO-8601 `DateCreated` ("2024-05-06T07:08:09.0000000Z") to unix seconds.
fn parse_added(v: &Value) -> i64 {
    let t = s(v, "DateCreated");
    let head = t.split('.').next().unwrap_or("").trim_end_matches('Z');
    chrono::NaiveDateTime::parse_from_str(head, "%Y-%m-%dT%H:%M:%S").map(|d| d.and_utc().timestamp()).unwrap_or(0)
}

/// Map one Jellyfin `BaseItemDto` into the neutral model.
pub fn item_from_json(v: &Value, backend_id: &str) -> Item {
    let kind = ItemKind::from_jellyfin(&s(v, "Type"));
    let ud = &v["UserData"];
    let ticks = |k: &str| v.get(k).and_then(|x| x.as_u64()).map(|t| t / TICKS);
    let source = v["MediaSources"].get(0);
    let streams = source.and_then(|m| m["MediaStreams"].as_array());
    let stream_of = |ty: &str| streams.and_then(|ss| ss.iter().find(|x| x["Type"] == ty));
    let video = stream_of("Video");
    let audio = stream_of("Audio");
    let number = |k: &str| v.get(k).and_then(|x| x.as_u64()).map(|n| n as u32);
    let (season_number, episode_number) = match kind {
        ItemKind::Season => (number("IndexNumber"), None),
        _ => (number("ParentIndexNumber"), number("IndexNumber")),
    };
    let names = |k: &str| -> Vec<String> {
        v[k].as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().or_else(|| x["Name"].as_str()).map(str::to_string)).collect())
            .unwrap_or_default()
    };
    Item {
        id: s(v, "Id"),
        backend_id: backend_id.to_string(),
        kind,
        title: s(v, "Name"),
        year: v.get("ProductionYear").and_then(|y| y.as_i64()).map(|y| y as i32),
        overview: s(v, "Overview"),
        genres: names("Genres"),
        studios: names("Studios"),
        rating: v.get("OfficialRating").and_then(|r| r.as_str()).filter(|r| !r.is_empty()).map(str::to_string),
        community_rating: v.get("CommunityRating").and_then(|r| r.as_f64()).map(|r| r as f32),
        runtime_secs: ticks("RunTimeTicks"),
        series_id: v.get("SeriesId").and_then(|x| x.as_str()).map(str::to_string),
        series_name: v.get("SeriesName").and_then(|x| x.as_str()).map(str::to_string),
        season_number,
        episode_number,
        resume_secs: ud.get("PlaybackPositionTicks").and_then(|x| x.as_u64()).map(|t| t / TICKS).unwrap_or(0),
        played: ud["Played"].as_bool().unwrap_or(false),
        favourite: ud["IsFavorite"].as_bool().unwrap_or(false),
        provider_ids: v["ProviderIds"]
            .as_object()
            .map(|o| o.iter().filter_map(|(k, x)| x.as_str().map(|x| (k.clone(), x.to_string()))).collect())
            .unwrap_or_default(),
        has_primary: v["ImageTags"].get("Primary").is_some(),
        backdrop_count: v["BackdropImageTags"].as_array().map(|a| a.len() as u32).unwrap_or(0),
        has_logo: v["ImageTags"].get("Logo").is_some(),
        primary_blurhash: v["ImageBlurHashes"]["Primary"]
            .as_object()
            .and_then(|o| o.values().next())
            .and_then(|h| h.as_str())
            .map(str::to_string),
        media: MediaSummary {
            container: source.and_then(|m| m["Container"].as_str()).map(str::to_string),
            width: video.and_then(|x| x["Width"].as_u64()).map(|w| w as u32),
            height: video.and_then(|x| x["Height"].as_u64()).map(|w| w as u32),
            video_codec: video.and_then(|x| x["Codec"].as_str()).map(str::to_string),
            audio_codec: audio.and_then(|x| x["Codec"].as_str()).map(str::to_string),
            channels: audio.and_then(|x| x["Channels"].as_u64()).map(|c| c as u32),
            bitrate: source.and_then(|m| m["Bitrate"].as_u64()),
            disc: source.and_then(|m| m["VideoType"].as_str().into_iter().chain(m["IsoType"].as_str()).find_map(|t| match t.to_ascii_lowercase().as_str() { "dvd" => Some("dvd".to_string()), "bluray" => Some("bluray".to_string()), _ => None })),
            hdr: video.and_then(|x| x["VideoRangeType"].as_str().or_else(|| x["VideoRange"].as_str())).and_then(|r| match r.to_ascii_lowercase().as_str() {
                "hdr10" | "hdr" => Some("hdr10".to_string()),
                "hdr10plus" => Some("hdr10+".to_string()),
                "hlg" => Some("hlg".to_string()),
                r if r.starts_with("dovi") => Some("dolbyvision".to_string()),
                _ => None,
            }),
            file_name: source.and_then(|m| m["Path"].as_str()).map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string()),
        },
        people: v["People"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|p| Person { id: s(p, "Id"), name: s(p, "Name"), role: s(p, "Role"), kind: s(p, "Type") })
                    .collect()
            })
            .unwrap_or_default(),
        added: parse_added(v),
        child_count: number("ChildCount"),
        unplayed: ud.get("UnplayedItemCount").and_then(|x| x.as_u64()).map(|n| n as u32),
        live: false,
        trickplay: crate::trickplay::parse(v),
    }
}

/// Build the `Items` query string for an [`ItemQuery`].
pub fn query_string(q: &ItemQuery) -> String {
    let enc = |s: &str| urlencoding::encode(s).into_owned();
    let mut p: Vec<String> = vec!["Recursive=true".into(), format!("Fields={FIELDS}")];
    if let Some(id) = &q.parent_id {
        p.push(format!("ParentId={id}"));
    }
    if !q.kinds.is_empty() {
        let names: Vec<&str> = q
            .kinds
            .iter()
            .filter_map(|k| {
                Some(match k {
                    ItemKind::Movie => "Movie",
                    ItemKind::Series => "Series",
                    ItemKind::Season => "Season",
                    ItemKind::Episode => "Episode",
                    ItemKind::MusicVideo => "MusicVideo",
                    ItemKind::Video => "Video",
                    ItemKind::Collection => "BoxSet",
                    _ => return None,
                })
            })
            .collect();
        if !names.is_empty() {
            p.push(format!("IncludeItemTypes={}", names.join(",")));
        }
    }
    p.push(format!("SortBy={}", q.sort_by.as_deref().unwrap_or("SortName")));
    p.push(format!("SortOrder={}", if q.descending { "Descending" } else { "Ascending" }));
    p.push(format!("StartIndex={}", q.start));
    p.push(format!("Limit={}", if q.limit == 0 { 100 } else { q.limit }));
    if let Some(t) = &q.search {
        p.push(format!("SearchTerm={}", enc(t)));
    }
    if !q.genres.is_empty() {
        p.push(format!("Genres={}", enc(&q.genres.join("|"))));
    }
    if !q.years.is_empty() {
        p.push(format!("Years={}", q.years.iter().map(|y| y.to_string()).collect::<Vec<_>>().join(",")));
    }
    if let Some(r) = q.min_community_rating {
        p.push(format!("MinCommunityRating={r}"));
    }
    if q.unplayed_only {
        p.push("IsPlayed=false".into());
    } else if q.played_only {
        p.push("IsPlayed=true".into());
    }
    if q.resumable {
        p.push("Filters=IsResumable".into());
    }
    if q.favourites_only {
        p.push("IsFavorite=true".into());
    }
    if let Some(id) = &q.person_id {
        p.push(format!("PersonIds={id}"));
    }
    if let Some(id) = &q.studio_id {
        p.push(format!("StudioIds={id}"));
    }
    p.join("&")
}

/// Append `api_key` unless the server already put one in the URL. Jellyfin's TranscodingUrl
/// carries its own; a second `api_key` makes the server answer 401.
pub fn with_api_key(url: &str, token: &str) -> String {
    let has = url.split('?').nth(1).map(|q| q.split('&').any(|kv| kv.to_ascii_lowercase().starts_with("api_key="))).unwrap_or(false);
    if has {
        return url.to_string();
    }
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}api_key={token}")
}

fn tracks_from_streams(streams: &[Value], base: &str, token: &str) -> (Vec<AudioTrack>, Vec<SubTrack>) {
    let mut audio = Vec::new();
    let mut subs = Vec::new();
    for st in streams {
        let index = st["Index"].as_i64().unwrap_or(-1) as i32;
        let title = st["DisplayTitle"].as_str().or_else(|| st["Title"].as_str()).unwrap_or("").to_string();
        let lang = st["Language"].as_str().filter(|l| !l.is_empty()).map(str::to_string);
        match st["Type"].as_str() {
            Some("Audio") => audio.push(AudioTrack {
                index,
                language: lang,
                codec: s(st, "Codec"),
                channels: st["Channels"].as_u64().map(|c| c as u32),
                default: st["IsDefault"].as_bool().unwrap_or(false),
                description: st["IsHearingImpaired"].as_bool().unwrap_or(false)
                    || title.to_lowercase().contains("descriptive")
                    || title.to_lowercase().split_whitespace().any(|w| w == "ad"),
                title,
            }),
            Some("Subtitle") => {
                let delivery_external = st["DeliveryMethod"].as_str() == Some("External");
                let url = st["DeliveryUrl"].as_str().filter(|u| !u.is_empty() && delivery_external).map(|u| with_api_key(&format!("{base}{u}"), token));
                subs.push(SubTrack {
                    index,
                    language: lang,
                    codec: s(st, "Codec"),
                    default: st["IsDefault"].as_bool().unwrap_or(false),
                    forced: st["IsForced"].as_bool().unwrap_or(false),
                    is_text: st["IsTextSubtitleStream"].as_bool().unwrap_or(false),
                    external_url: url,
                    title,
                });
            }
            _ => {}
        }
    }
    (audio, subs)
}

/// Turn a PlaybackInfo reply into a plan. Pure, so it is tested on recorded JSON.
pub fn plan_from_playback_info(v: &Value, item_id: &str, base: &str, token: &str, opts: &PlayOpts) -> Result<PlaybackPlan> {
    let src = v["MediaSources"].get(0).context("server returned no media source")?;
    let ms_id = s(src, "Id");
    let play_session_id = s(v, "PlaySessionId");
    let streams = src["MediaStreams"].as_array().cloned().unwrap_or_default();
    let (audio, subtitles) = tracks_from_streams(&streams, base, token);
    let runtime_secs = src["RunTimeTicks"].as_u64().map(|t| t / TICKS);
    let can_direct = src["SupportsDirectPlay"].as_bool().unwrap_or(false);
    let transcoding_url = src["TranscodingUrl"].as_str().filter(|u| !u.is_empty());

    let (method, url, reasons) = match (opts.mode, can_direct, transcoding_url) {
        (TranscodeMode::Direct, _, _) | (TranscodeMode::Auto, true, _) => (
            PlayMethod::DirectPlay,
            format!("{base}/Videos/{item_id}/stream?static=true&mediaSourceId={ms_id}&api_key={token}"),
            vec![],
        ),
        (_, _, Some(t)) => {
            let reasons = t
                .split(['?', '&'])
                .find_map(|kv| kv.strip_prefix("TranscodeReasons="))
                .map(|r| r.split(',').map(str::to_string).collect())
                .unwrap_or_default();
            (PlayMethod::Transcode, with_api_key(&format!("{base}{t}"), token), reasons)
        }
        (_, true, None) => (
            PlayMethod::DirectPlay,
            format!("{base}/Videos/{item_id}/stream?static=true&mediaSourceId={ms_id}&api_key={token}"),
            vec![],
        ),
        _ => bail!("the server can neither direct play nor transcode this item"),
    };
    Ok(PlaybackPlan {
        item_id: item_id.to_string(),
        media_source_id: ms_id,
        method,
        url,
        audio_url: None,
        container: src["Container"].as_str().map(str::to_string),
        play_session_id,
        audio,
        subtitles,
        runtime_secs,
        transcode_reasons: reasons,
    })
}

pub fn segments_from_json(v: &Value) -> Vec<Segment> {
    v["Items"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let kind = match x["Type"].as_str()? {
                        "Intro" => SegmentKind::Intro,
                        "Outro" => SegmentKind::Outro,
                        "Recap" => SegmentKind::Recap,
                        "Preview" => SegmentKind::Preview,
                        "Commercial" => SegmentKind::Commercial,
                        _ => return None,
                    };
                    let start = x["StartTicks"].as_u64()? as f64 / TICKS as f64;
                    let end = x["EndTicks"].as_u64()? as f64 / TICKS as f64;
                    (end > start).then_some(Segment { kind, start_secs: start, end_secs: end })
                })
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------- jellyfin ---

pub struct JellyfinVideo {
    id: String,
    client: Client,
}

impl JellyfinVideo {
    pub fn new(backend_id: &str, client: Client) -> Self {
        Self { id: backend_id.to_string(), client }
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    fn uid(&self) -> &str {
        self.client.user_id()
    }

    /// Art URL for an item, falling back to its series (episodes often have no still) or season.
    pub fn image_url_for(&self, it: &Item, kind: &str, max_height: u32) -> Option<String> {
        let own = match kind {
            "Backdrop" => it.backdrop_count > 0,
            "Logo" => it.has_logo,
            _ => it.has_primary,
        };
        let id = if own { Some(it.id.as_str()) } else { it.series_id.as_deref() };
        VideoBackend::image_url(self, id?, kind, 0, max_height)
    }

    fn map(&self, v: &Value) -> Item {
        item_from_json(v, &self.id)
    }

    /// Genre names present in a library (or everywhere when `parent` is None).
    pub fn genres(&self, parent: Option<&str>) -> Result<Vec<String>> {
        let parent = parent.map(|p| format!("&ParentId={p}")).unwrap_or_default();
        let v = self.client.get(&format!("/Genres?userId={}&SortBy=SortName{parent}", self.uid()))?;
        Ok(v["Items"].as_array().map(|a| a.iter().filter_map(|g| g["Name"].as_str().map(str::to_string)).collect()).unwrap_or_default())
    }

    /// Live TV channels from the server's tuners (empty when none are configured).
    /// The channel's current program, if any, is returned as `overview`.
    pub fn live_channels(&self) -> Result<Vec<Item>> {
        let v = self.client.get(&format!("/LiveTv/Channels?userId={}&AddCurrentProgram=true&Limit=500&SortBy=SortName", self.uid()))?;
        Ok(v["Items"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|c| {
                        let mut it = item_from_json(c, &self.id);
                        it.kind = ItemKind::Channel;
                        it.overview = c["CurrentProgram"]["Name"].as_str().unwrap_or("").to_string();
                        it.episode_number = c["Number"].as_str().and_then(|n| n.parse().ok());
                        it
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// The trailers stored with a film on the server (Jellyfin's `LocalTrailers`); empty when it has none.
    pub fn local_trailers(&self, item_id: &str) -> Result<Vec<Item>> {
        self.list(&format!("/Users/{}/Items/{item_id}/LocalTrailers", self.uid()))
    }

    fn list(&self, path: &str) -> Result<Vec<Item>> {
        let v = self.client.get(path)?;
        let arr = v.get("Items").and_then(|i| i.as_array()).or_else(|| v.as_array());
        Ok(arr.map(|a| a.iter().map(|x| self.map(x)).collect()).unwrap_or_default())
    }

    fn playing_body(&self, s: &PlaySession, pos: u64, paused: Option<bool>) -> Value {
        let mut b = json!({
            "ItemId": s.item_id,
            "MediaSourceId": s.media_source_id,
            "PlaySessionId": s.play_session_id,
            "PositionTicks": pos * TICKS,
            "PlayMethod": s.method.jellyfin_name(),
            "CanSeek": true,
        });
        if let Some(p) = paused {
            b["IsPaused"] = json!(p);
        }
        b
    }
}

/// `first` keeps its order (most recently played first); anything in `extra` that is not already there follows; each item once.
pub(crate) fn merge_resume(first: Vec<Item>, extra: Vec<Item>, limit: usize) -> Vec<Item> {
    let mut seen = std::collections::HashSet::new();
    first.into_iter().chain(extra).filter(|i| seen.insert(i.id.clone())).take(limit).collect()
}

impl VideoBackend for JellyfinVideo {
    fn id(&self) -> &str {
        &self.id
    }

    fn libraries(&self) -> Result<Vec<Library>> {
        let v = self.client.get(&format!("/Users/{}/Views", self.uid()))?;
        Ok(v["Items"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|x| Library { id: s(x, "Id"), name: s(x, "Name"), collection_type: s(x, "CollectionType") })
                    .filter(|l| l.is_video())
                    .collect()
            })
            .unwrap_or_default())
    }

    fn items(&self, q: &ItemQuery) -> Result<Page<Item>> {
        let v = self.client.get(&format!("/Users/{}/Items?{}", self.uid(), query_string(q)))?;
        let items: Vec<Item> = v["Items"].as_array().map(|a| a.iter().map(|x| self.map(x)).collect()).unwrap_or_default();
        let total = v["TotalRecordCount"].as_u64().unwrap_or(items.len() as u64);
        Ok(Page { items, total })
    }

    fn item(&self, id: &str) -> Result<Item> {
        let v = self.client.get(&format!("/Users/{}/Items/{id}", self.uid()))?;
        Ok(self.map(&v))
    }

    fn seasons(&self, series_id: &str) -> Result<Vec<Item>> {
        self.list(&format!("/Shows/{series_id}/Seasons?userId={}&Fields={FIELDS}", self.uid()))
    }

    fn episodes(&self, series_id: &str, season_id: Option<&str>) -> Result<Vec<Item>> {
        let season = season_id.map(|s| format!("&seasonId={s}")).unwrap_or_default();
        self.list(&format!("/Shows/{series_id}/Episodes?userId={}&Fields={FIELDS}{season}", self.uid()))
    }

    fn next_up(&self, limit: u64) -> Result<Vec<Item>> {
        self.list(&format!("/Shows/NextUp?userId={}&Limit={limit}&Fields={FIELDS}", self.uid()))
    }

    fn resume(&self, limit: u64) -> Result<Vec<Item>> {
        // Some servers' Resume endpoint returns episodes only and never a movie you stopped part-way through, so the movies and
        // episodes that are resumable are also asked for directly, most recently played first, and the two lists are merged.
        let resume = self.list(&format!("/Users/{}/Items/Resume?MediaTypes=Video&Limit={limit}&Fields={FIELDS}", self.uid()));
        let resumable = self.list(&format!(
            "/Users/{}/Items?Filters=IsResumable&MediaTypes=Video&Recursive=true&SortBy=DatePlayed&SortOrder=Descending&Limit={limit}&Fields={FIELDS}",
            self.uid()
        ));
        match (resume, resumable) {
            (Ok(a), Ok(b)) => Ok(merge_resume(b, a, limit as usize)),
            (Ok(a), Err(_)) => Ok(a),
            (Err(_), Ok(b)) => Ok(b),
            (Err(e), Err(_)) => Err(e),
        }
    }

    fn latest(&self, library_id: &str, limit: u64) -> Result<Vec<Item>> {
        self.list(&format!("/Users/{}/Items/Latest?ParentId={library_id}&Limit={limit}&Fields={FIELDS}", self.uid()))
    }

    fn similar(&self, id: &str, limit: u64) -> Result<Vec<Item>> {
        self.list(&format!("/Items/{id}/Similar?userId={}&Limit={limit}&Fields={FIELDS}", self.uid()))
    }

    fn search(&self, term: &str, limit: u64) -> Result<Vec<Item>> {
        let q = ItemQuery {
            search: Some(term.to_string()),
            kinds: vec![ItemKind::Movie, ItemKind::Series, ItemKind::Episode, ItemKind::MusicVideo, ItemKind::Video],
            limit,
            ..Default::default()
        };
        Ok(self.items(&q)?.items)
    }

    fn playback_info(&self, id: &str, profile: &Value, opts: &PlayOpts) -> Result<PlaybackPlan> {
        let mut body = json!({
            "UserId": self.uid(),
            "DeviceProfile": profile,
            "EnableDirectPlay": opts.mode != TranscodeMode::Transcode,
            "EnableDirectStream": opts.mode != TranscodeMode::Transcode,
            "EnableTranscoding": opts.mode != TranscodeMode::Direct,
            "AutoOpenLiveStream": true,
        });
        if opts.max_bitrate > 0 {
            body["MaxStreamingBitrate"] = json!(opts.max_bitrate);
        }
        if opts.start_secs > 0 {
            body["StartTimeTicks"] = json!(opts.start_secs * TICKS);
        }
        if let Some(a) = opts.audio_index {
            body["AudioStreamIndex"] = json!(a);
        }
        if let Some(sub) = opts.subtitle_index {
            body["SubtitleStreamIndex"] = json!(sub);
        }
        let v = self.client.post_json(&format!("/Items/{id}/PlaybackInfo"), body)?;
        plan_from_playback_info(&v, id, self.client.base(), self.client.token(), opts)
    }

    fn report_start(&self, s: &PlaySession, position_secs: u64) -> Result<()> {
        self.client.post_json("/Sessions/Playing", self.playing_body(s, position_secs, None)).map(|_| ())
    }

    fn report_progress(&self, s: &PlaySession, position_secs: u64, paused: bool) -> Result<()> {
        self.client.post_json("/Sessions/Playing/Progress", self.playing_body(s, position_secs, Some(paused))).map(|_| ())
    }

    fn report_stop(&self, s: &PlaySession, position_secs: u64) -> Result<()> {
        self.client.post_json("/Sessions/Playing/Stopped", self.playing_body(s, position_secs, None)).map(|_| ())
    }

    fn set_watched(&self, id: &str, watched: bool) -> Result<()> {
        let path = format!("/Users/{}/PlayedItems/{id}", self.uid());
        if watched {
            self.client.post_empty(&path)
        } else {
            self.client.delete(&path)
        }
    }

    fn set_favourite(&self, id: &str, fav: bool) -> Result<()> {
        let path = format!("/Users/{}/FavoriteItems/{id}", self.uid());
        if fav {
            self.client.post_empty(&path)
        } else {
            self.client.delete(&path)
        }
    }

    fn segments(&self, id: &str) -> Result<Vec<Segment>> {
        // Servers without the Media Segments API answer 404: treat as "none".
        match self.client.get(&format!("/MediaSegments/{id}")) {
            Ok(v) => Ok(segments_from_json(&v)),
            Err(_) => Ok(vec![]),
        }
    }

    fn image_url(&self, item_id: &str, kind: &str, index: u32, max_height: u32) -> Option<String> {
        if item_id.is_empty() {
            return None;
        }
        let idx = if kind == "Backdrop" { format!("/{index}") } else { String::new() };
        Some(format!(
            "{}/Items/{item_id}/Images/{kind}{idx}?maxHeight={max_height}&quality=90&api_key={}",
            self.client.base(),
            self.client.token()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movie_json() -> Value {
        json!({
            "Id": "m1", "Name": "Sintel", "Type": "Movie", "ProductionYear": 2010,
            "Overview": "A girl and a dragon.", "Genres": ["Animation", "Fantasy"],
            "Studios": [{"Name": "Blender", "Id": "s1"}], "OfficialRating": "PG",
            "CommunityRating": 7.6, "RunTimeTicks": 5_280_000_000u64,
            "DateCreated": "2024-05-06T07:08:09.0000000Z",
            "UserData": {"PlaybackPositionTicks": 600_000_000u64, "Played": false, "IsFavorite": true},
            "ProviderIds": {"Imdb": "tt1727587", "Tmdb": "45745"},
            "ImageTags": {"Primary": "abc", "Logo": "def"},
            "BackdropImageTags": ["x", "y"],
            "ImageBlurHashes": {"Primary": {"abc": "LEHV6nWB2yk8"}},
            "MediaSources": [{"Container": "mkv", "Bitrate": 8_000_000u64, "MediaStreams": [
                {"Type": "Video", "Codec": "hevc", "Width": 3840, "Height": 1634},
                {"Type": "Audio", "Codec": "eac3", "Channels": 6}
            ]}],
            "People": [{"Id": "p1", "Name": "Halina Reijn", "Role": "Sintel", "Type": "Actor"}],
        })
    }

    #[test]
    fn maps_a_full_movie_and_maps_episode_and_season_numbering() {
        // Merged from `maps_a_full_movie` and `maps_episode_and_season_numbering`; each runs in its own closure.
        (|| {
        let it = item_from_json(&movie_json(), "jf1");
        assert_eq!((it.id.as_str(), it.kind, it.title.as_str(), it.year), ("m1", ItemKind::Movie, "Sintel", Some(2010)));
        assert_eq!(it.runtime_secs, Some(528));
        assert_eq!(it.resume_secs, 60);
        assert!((it.progress().unwrap() - 60.0 / 528.0).abs() < 1e-4);
        assert!(it.favourite && !it.played && it.has_primary && it.has_logo);
        assert_eq!(it.backdrop_count, 2);
        assert_eq!(it.primary_blurhash.as_deref(), Some("LEHV6nWB2yk8"));
        assert_eq!(it.studios, vec!["Blender"]);
        assert_eq!(it.provider_ids["Imdb"], "tt1727587");
        assert_eq!(it.media.resolution_label(), Some("4K"));
        // The shared format badges come from the same fields.
        assert!(it.media.brands().iter().any(|b| b.label == "4K") && it.media.brands().iter().any(|b| b.label == "H.265"));
        
        assert_eq!((it.media.video_codec.as_deref(), it.media.audio_codec.as_deref(), it.media.channels), (Some("hevc"), Some("eac3"), Some(6)));
        assert_eq!(it.people[0].name, "Halina Reijn");
        assert!(it.added > 1_700_000_000);
        assert_eq!(it.backend_id, "jf1");
    })();
        (|| {
        let ep = item_from_json(&json!({"Id":"e","Type":"Episode","Name":"Pilot","SeriesName":"Show","SeriesId":"sr","ParentIndexNumber":1,"IndexNumber":2}), "b");
        assert_eq!(ep.episode_label().as_deref(), Some("S1E2"));
        let season = item_from_json(&json!({"Id":"s","Type":"Season","Name":"Season 3","IndexNumber":3}), "b");
        assert_eq!((season.season_number, season.episode_number), (Some(3), None));
    })();
    }

    #[test]
    fn tolerates_sparse_and_odd_json_and_watched_state_filters_map_to_server_parameters() {
        // Merged from `tolerates_sparse_and_odd_json` and `watched_state_filters_map_to_server_parameters`; each runs in its own closure.
        (|| {
        let it = item_from_json(&json!({"Id":"x"}), "b");
        assert_eq!(it.kind, ItemKind::Unknown);
        assert!(it.title.is_empty() && it.genres.is_empty() && it.runtime_secs.is_none() && it.added == 0);
        let _ = item_from_json(&json!(null), "b");
        let _ = item_from_json(&json!({"Genres": "notalist", "MediaSources": 5, "People": {}}), "b");
    })();
        (|| {
        let q = |f: &dyn Fn(&mut ItemQuery)| { let mut q = ItemQuery::default(); f(&mut q); query_string(&q) };
        assert!(q(&|x| x.played_only = true).contains("IsPlayed=true"));
        assert!(q(&|x| x.unplayed_only = true).contains("IsPlayed=false"));
        let both = q(&|x| { x.unplayed_only = true; x.played_only = true; });
        assert!(both.contains("IsPlayed=false") && !both.contains("IsPlayed=true"), "unwatched wins; never both");
        assert!(q(&|x| x.resumable = true).contains("Filters=IsResumable"));
        let none = q(&|_| {});
        assert!(!none.contains("IsPlayed") && !none.contains("IsResumable"));
        let g = q(&|x| x.genres = vec!["Sci-Fi".into(), "Action & Adventure".into()]);
        assert!(g.contains("Genres=Sci-Fi%7CAction%20%26%20Adventure"), "{g}");
    })();
    }

    #[test]
    fn query_string_encodes_and_defaults() {
        let q = ItemQuery {
            parent_id: Some("lib".into()),
            kinds: vec![ItemKind::Movie, ItemKind::Series],
            search: Some("war & peace".into()),
            genres: vec!["Sci-Fi".into(), "Action".into()],
            years: vec![2010, 2011],
            unplayed_only: true,
            descending: true,
            ..Default::default()
        };
        let s = query_string(&q);
        assert!(s.contains("ParentId=lib") && s.contains("IncludeItemTypes=Movie,Series"));
        assert!(s.contains("SearchTerm=war%20%26%20peace"), "{s}");
        assert!(s.contains("Genres=Sci-Fi%7CAction") && s.contains("Years=2010,2011"));
        assert!(s.contains("IsPlayed=false") && s.contains("SortOrder=Descending") && s.contains("Limit=100"));
        assert!(!s.contains("IsFavorite"));
    }

    fn playback_info(can_direct: bool, transcode: Option<&str>) -> Value {
        let mut src = json!({
            "Id": "ms1", "Container": "mkv", "SupportsDirectPlay": can_direct, "RunTimeTicks": 5_280_000_000u64,
            "MediaStreams": [
                {"Type":"Video","Index":0,"Codec":"hevc"},
                {"Type":"Audio","Index":1,"Codec":"eac3","Language":"eng","DisplayTitle":"English EAC3 5.1","IsDefault":true,"Channels":6},
                {"Type":"Audio","Index":2,"Codec":"aac","Language":"eng","DisplayTitle":"English (Descriptive)","Channels":2},
                {"Type":"Subtitle","Index":3,"Codec":"subrip","Language":"eng","IsTextSubtitleStream":true,"DeliveryMethod":"External","DeliveryUrl":"/Videos/m1/ms1/Subtitles/3/0/Stream.srt"},
                {"Type":"Subtitle","Index":4,"Codec":"pgssub","Language":"fra","IsForced":true,"IsTextSubtitleStream":false,"DeliveryMethod":"Embed"}
            ]
        });
        if let Some(t) = transcode {
            src["TranscodingUrl"] = json!(t);
        }
        json!({"PlaySessionId": "ps1", "MediaSources": [src]})
    }

    #[test]
    fn auto_prefers_direct_play_when_the_server_allows_it_and_transcode_url_and_reasons_are_parsed() {
        // Merged from `auto_prefers_direct_play_when_the_server_allows_it` and `transcode_url_and_reasons_are_parsed`; each runs in its own closure.
        (|| {
        let plan = plan_from_playback_info(&playback_info(true, None), "m1", "http://h", "TOK", &PlayOpts::default()).unwrap();
        assert_eq!(plan.method, PlayMethod::DirectPlay);
        assert_eq!(plan.url, "http://h/Videos/m1/stream?static=true&mediaSourceId=ms1&api_key=TOK");
        assert_eq!(plan.play_session_id, "ps1");
        assert_eq!(plan.runtime_secs, Some(528));
    })();
        (|| {
        let t = "/videos/m1/master.m3u8?MediaSourceId=ms1&TranscodeReasons=VideoCodecNotSupported,AudioCodecNotSupported";
        let plan = plan_from_playback_info(&playback_info(false, Some(t)), "m1", "http://h", "TOK", &PlayOpts::default()).unwrap();
        assert_eq!(plan.method, PlayMethod::Transcode);
        assert!(plan.url.starts_with("http://h/videos/m1/master.m3u8?") && plan.url.ends_with("&api_key=TOK"));
        assert_eq!(plan.transcode_reasons, vec!["VideoCodecNotSupported", "AudioCodecNotSupported"]);
    })();
    }

    use mde_media_core::jellyfin::{ClientInfo, Error, Http, Request, Response};
    use std::sync::{Arc, Mutex};

    /// Records every request and answers 204.
    struct Rec(Mutex<Vec<Request>>);
    impl Http for Rec {
        fn send(&self, r: &Request) -> std::result::Result<Response, Error> {
            self.0.lock().unwrap().push(r.clone());
            Ok(Response { status: 204, content_type: String::new(), body: vec![] })
        }
    }

    #[test]
    fn progress_reports_hit_the_right_endpoints_with_ticks_and_session_ids_and_api_key_is_never_duplicated() {
        // Merged from `progress_reports_hit_the_right_endpoints_with_ticks_and_session_ids` and `api_key_is_never_duplicated`; each runs in its own closure.
        (|| {
        let rec = Arc::new(Rec(Mutex::new(vec![])));
        let client = Client::with_http("http://h", ClientInfo::new("T", "d"), rec.clone()).with_session("TOK", "UID");
        let be = JellyfinVideo::new("b", client);
        let s = PlaySession { item_id: "i1".into(), media_source_id: "ms".into(), play_session_id: "ps".into(), method: PlayMethod::Transcode };
        be.report_start(&s, 0).unwrap();
        be.report_progress(&s, 90, true).unwrap();
        be.report_stop(&s, 125).unwrap();
        be.set_watched("i1", true).unwrap();
        be.set_watched("i1", false).unwrap();
        be.set_favourite("i1", true).unwrap();
        be.set_favourite("i1", false).unwrap();
        let seen = rec.0.lock().unwrap();
        let line = |i: usize| format!("{} {}", seen[i].method, seen[i].url);
        assert_eq!(line(0), "POST http://h/Sessions/Playing");
        assert_eq!(line(1), "POST http://h/Sessions/Playing/Progress");
        assert_eq!(line(2), "POST http://h/Sessions/Playing/Stopped");
        assert_eq!(line(3), "POST http://h/Users/UID/PlayedItems/i1");
        assert_eq!(line(4), "DELETE http://h/Users/UID/PlayedItems/i1");
        assert_eq!(line(5), "POST http://h/Users/UID/FavoriteItems/i1");
        assert_eq!(line(6), "DELETE http://h/Users/UID/FavoriteItems/i1");
        let b = seen[1].body.as_ref().unwrap();
        assert_eq!(b["PositionTicks"], 900_000_000u64, "90 s in 100 ns ticks");
        assert_eq!((b["IsPaused"].as_bool(), b["ItemId"].as_str(), b["PlaySessionId"].as_str(), b["MediaSourceId"].as_str()), (Some(true), Some("i1"), Some("ps"), Some("ms")));
        assert_eq!(b["PlayMethod"], "Transcode");
        assert!(seen[0].body.as_ref().unwrap().get("IsPaused").is_none(), "start has no pause flag");
        assert_eq!(seen[2].body.as_ref().unwrap()["PositionTicks"], 1_250_000_000u64);
        assert!(seen.iter().all(|r| r.headers.iter().any(|(k, v)| k == "X-Emby-Token" && v == "TOK")), "all authenticated");
    })();
        (|| {
        assert_eq!(with_api_key("http://h/x", "T"), "http://h/x?api_key=T");
        assert_eq!(with_api_key("http://h/x?a=1", "T"), "http://h/x?a=1&api_key=T");
        // The server's transcode URL already has one: leave it alone (a duplicate gives a 401).
        assert_eq!(with_api_key("http://h/m.m3u8?a=1&api_key=T&b=2", "T"), "http://h/m.m3u8?a=1&api_key=T&b=2");
        assert_eq!(with_api_key("http://h/m.m3u8?a=1&API_KEY=T", "T"), "http://h/m.m3u8?a=1&API_KEY=T", "case-insensitive");
        // A path or value merely containing the text is not a parameter.
        assert_eq!(with_api_key("http://h/api_key=/x", "T"), "http://h/api_key=/x?api_key=T");
        let t = "/videos/m1/master.m3u8?MediaSourceId=ms1&api_key=TOK&TranscodeReasons=DirectPlayError";
        let plan = plan_from_playback_info(&playback_info(false, Some(t)), "m1", "http://h", "TOK", &PlayOpts::default()).unwrap();
        assert_eq!(plan.url.matches("api_key=").count(), 1, "{}", plan.url);
        assert_eq!(plan.transcode_reasons, vec!["DirectPlayError"]);
    })();
    }

    #[test]
    fn forced_modes_override_auto_and_tracks_and_sidecar_subtitles() {
        // Merged from `forced_modes_override_auto` and `tracks_and_sidecar_subtitles`; each runs in its own closure.
        (|| {
        let t = "/videos/m1/master.m3u8?x=1";
        let forced = PlayOpts { mode: TranscodeMode::Transcode, ..Default::default() };
        assert_eq!(plan_from_playback_info(&playback_info(true, Some(t)), "m1", "http://h", "T", &forced).unwrap().method, PlayMethod::Transcode);
        let direct = PlayOpts { mode: TranscodeMode::Direct, ..Default::default() };
        assert_eq!(plan_from_playback_info(&playback_info(false, Some(t)), "m1", "http://h", "T", &direct).unwrap().method, PlayMethod::DirectPlay);
        assert!(plan_from_playback_info(&playback_info(false, None), "m1", "http://h", "T", &PlayOpts::default()).is_err(), "no way to play");
    })();
        (|| {
        let plan = plan_from_playback_info(&playback_info(true, None), "m1", "http://h", "TOK", &PlayOpts::default()).unwrap();
        assert_eq!(plan.audio.len(), 2);
        assert!(plan.audio[0].default && !plan.audio[0].description);
        assert!(plan.audio[1].description, "'Descriptive' marks audio description");
        assert_eq!(plan.subtitles.len(), 2);
        assert_eq!(plan.subtitles[0].external_url.as_deref(), Some("http://h/Videos/m1/ms1/Subtitles/3/0/Stream.srt?api_key=TOK"));
        assert!(plan.subtitles[0].is_text);
        assert!(plan.subtitles[1].forced && !plan.subtitles[1].is_text && plan.subtitles[1].external_url.is_none());
    })();
    }

    #[test]
    fn segments_parse_and_drop_bad_ones() {
        let v = json!({"Items": [
            {"Type":"Intro","StartTicks": 100_000_000u64, "EndTicks": 600_000_000u64},
            {"Type":"Outro","StartTicks": 5_000_000_000u64, "EndTicks": 5_280_000_000u64},
            {"Type":"Weird","StartTicks": 1u64, "EndTicks": 2u64},
            {"Type":"Intro","StartTicks": 9u64, "EndTicks": 9u64}
        ]});
        let s = segments_from_json(&v);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].kind, s[0].start_secs, s[0].end_secs), (SegmentKind::Intro, 10.0, 60.0));
        assert!(segments_from_json(&json!(null)).is_empty());
    }

    #[test]
    fn resume_merges_the_movie_list_with_the_servers_own_each_item_once_in_order() {
        let it = |id: &str| Item { id: id.into(), ..Default::default() };
        let m = merge_resume(vec![it("film"), it("ep1")], vec![it("ep1"), it("ep2"), it("ep3")], 3);
        assert_eq!(m.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["film", "ep1", "ep2"]);
        assert!(merge_resume(vec![], vec![], 5).is_empty());
    }
}
