# EPIC: Series Hero — TV shows in MDE Leanback (W1300–W1349)

Opened 2026-12-06 from a 25-question interview with the owner. Goal: the TV side of Leanback becomes a lean-back series
experience where **the series is the hero**, every episode of a show is listed (one vertical list, only while scrolling
episodes), and episodes you do not have are greyed — with a Sonarr/Radarr/Prowlarr/NZBGet stack on the media server to fetch them,
managed jointly from every Leanback box's Settings.

Look: the approved Leanback panel style (`EPIC-PLAYBAR.md`, "The look to use everywhere"): dark rounded panels, amber `#ff9a1f`
Carbon icons, white bold titles with an amber second line, unavailable things greyed, not removed.

## 1. Audit (2026-12-06)

| # | Finding | Where |
|---|---|---|
| A1 | **Pluto on-demand (series and movies) played Pluto's takedown slate ("device not supported").** The VOD URL skipped the `/v2` stitcher; the old stitcher now answers every title with `ptv_takedownslates`. Verified by fetching both playlists and playing the `/v2` one headless in playbin3 (video, 2 audio, subtitles; no error). | `mde-video/src/pluto.rs` `vod_stream_url` — **fixed (W1300)** |
| A2 | The episode page is a one-at-a-time carousel (Left/Right one episode, Up/Down a season). No series hero, no list, no overview of the show. | `mde-leanback-app/src/adapters/episode_screen.rs` |
| A3 | Only episodes on disk are fetched: no missing/virtual episodes, no premiere dates, so nothing can be greyed or marked upcoming. | `jf::show_episodes`, `backend.rs` `episodes()` |
| A4 | TV page: "All shows" stops at 120 (shows past 120 are unreachable); "Pluto shows" is one flat shelf of ~3,700 titles. No unwatched counts on posters. | `jf::tv_shelves`, `jf::streaming_shows` |
| A5 | Pluto episodes never carry watched/resume state (always unplayed, resume 0), so "next to watch" on a Pluto show is always S1E1. | `jf::show_episodes` (Pluto arm) |
| A6 | Series metadata the hero needs (status, end year, network, cast, logo/backdrop) is not requested in the episode-page path. | `jf.rs`, `FIELDS` in `backend.rs` |
| A7 | Legacy `mde-video/src/ui/lb.rs` still carries its own Shows route (60 newest, play-next, "Lean Back has no detail page"). The set-top uses `mde-leanback-app`; confirm unused and remove or leave untouched. | `mde-video/src/ui/lb.rs:562, 1014` |

## 2. Owner decisions (Q1–Q25, 2026-12-06)

| Q | Topic | Decision |
|---|---|---|
| 1 | Sources | Jellyfin series + Pluto VOD series. (Pluto series did not open: "device not supported" → A1) |
| 2 | Full episode list | Jellyfin's missing/virtual episodes (its TVDB/TMDB metadata) |
| 3 | Unaired episodes | Greyed with air date **and** a distinct "Upcoming" style (different from missing) |
| 4 | OK on a greyed episode | Shows info only (synopsis overlay); nothing plays |
| 5 | OK on a series tile | Opens the series page (play-next moves to the hero's first button) |
| 6 | Hero layout | Full-bleed backdrop, dark left gradient, logo/title, meta line, overview, buttons bottom-left |
| 7 | Hero buttons | Play next / Resume (one smart button) · Play from start · Mark series watched · **Queue an update in Sonarr** |
| 8 | Hero details | Years + status + seasons · Progress ("18 of 40 watched · 32 in library") · Network + top cast |
| 9 | List behaviour | Hero shrinks, list rises: Down from the hero collapses it to a slim title strip (backdrop stays, dimmed); a full-width vertical episode list takes the screen. Up at the top restores the hero |
| 10 | Seasons | Season tabs (S1 S2 … Specials) above the list; one season at a time |
| 11 | Episode row | Landscape thumbnail · title · one-line synopsis (full on focus) · runtime + air date · watched check / progress bar |
| 12 | First focus | Next to watch (resume, else first unwatched present episode) |
| 13 | Missing row | Dimmed (~40 %) + chip with Sonarr state: Not in library / Wanted / Searching / Downloading 42 % / Upcoming |
| 14 | Specials | Last tab, "Specials" |
| 15 | Row actions | Info: full synopsis · Toggle watched · Mark season watched (season tab) · Sonarr: search this episode (missing rows) |
| 16 | Episode ends | Follow the existing "autoplay next" setting: on → next *present* episode (skip missing); off → back to the series page, next episode focused |
| 17 | TV page | Shelves incl. Pluto: Next up, Continue watching, Recently added, New episodes, All shows A–Z (no 120 cap, letter jump), Free on Pluto (by genre, not one flat shelf) |
| 18 | Show tiles | Portrait poster + amber unwatched-count badge |
| 19 | Hero motion | Slow pan (Ken Burns) on the backdrop; no theme music |
| 20 | Radarr / movies | All three: install Radarr; movie hero with "Request in Radarr" for missing collection entries; Leanback search finds shows/movies not in the library and requests them |
| 21 | Server | 172.20.0.2 is Fedora Server with Podman already. Run the stack as Podman containers (Quadlet/systemd units, restart on boot) |
| 22 | Download client | NZBGet container |
| 23 | Library paths | Read Jellyfin's TV/Movie library folders on the host; point Sonarr/Radarr root folders there |
| 24 | Joint management | Each box talks to the *arr APIs directly (found on the LAN; shared API keys handed over during pairing). Settings panel reads `/health` + `/system/status`; no extra server process |
| 25 | Process | Write this epic, then build in stages |

### Proposed remote mapping (confirm with owner)

On an episode row: **OK / Green** play (present) or Info (missing) · **Info** full synopsis · **Yellow** toggle watched (on a
season tab: mark the season watched) · **Blue** on a missing row: search in Sonarr (on a present row Blue keeps "plays your copy")
· **Red** keeps "record" for Pluto episodes.

### Addendum (2026-12-06): the Back End Stack

Owner: Jellyfin and Airsonic run on the same host (172.20.0.2); with the arr pod they make up the **Back End Stack** of the platform,
all in the same management pattern. Settings gets one page, **Back End Stack** (was "Media management"), showing health of Jellyfin,
Airsonic, Sonarr, Radarr, Prowlarr and NZBGet, with search-all-missing, pause/resume downloads, and restart for the three *arr apps.
Decision: Jellyfin and Airsonic are **watched, not managed from the TV** (no restart, no recreate): they hold the household's library,
play counts and Airsonic play queue, which cannot be restored. Health uses Jellyfin's public info and Airsonic's unauthenticated ping
(read-only). Whether to also bring them under Quadlet units (so every member is a systemd service) is a later, separate decision made
after a read-only survey of how they run today.

## 3. Rules for this epic

- Shared servers: read first (memory rule). Writes to Jellyfin (watched flags) and Sonarr/Radarr searches are user actions only;
  tests never mark anything watched or start library playback. Pluto is used for anything that must play.
- Server work on 172.20.0.2: survey read-only first (podman ps, existing units, Jellyfin library paths, free disk), print it, then
  install. The root password given in the interview is not written to the repo, memory or any file; prefer setting up an SSH key on
  first use and asking the owner before that.
- NZB indexer and lookup-service credentials: ask the owner when Stage 4 starts. Stored in libsecret on boxes / container config on the
  server, never in the repo.
- YouTube rule unchanged (English everywhere).

## 4. Stages and items

| W | Stage | Item | Status |
|---|---|---|---|
| W1300 | 1 | Pluto VOD through the `/v2` stitcher (A1) | **done 2026-12-06** — test added; playbin3 decodes the real episode. Needs a deploy to the TV box and an on-screen check. |
| W1301 | 1 | Pluto episodes keep watched/resume locally (A5) so "next to watch" works for Pluto shows | todo |
| W1305 | 2 | Backend: episodes incl. missing (`IsMissing`, `LocationType`, `PremiereDate`), series detail (status, end date, studios, people, logo/backdrop tags) | todo |
| W1306 | 2 | Headless `SeriesScreen` model in `mde-leanback` (hero ⇄ list modes, season tabs, focus rules Q9–Q16), unit-tested | todo |
| W1307 | 2 | GTK view: full-bleed hero, Ken Burns pan, collapse animation, episode rows (thumb, synopsis, runtime/air date, watched/progress, grey/upcoming styles) | todo |
| W1308 | 2 | Row and hero actions: smart Play, Play from start, Mark series/season/episode watched, Info overlay | todo |
| W1309 | 2 | End-of-episode return / autoplay-next skipping missing (Q16) | todo |
| W1310 | 2 | Replace `EpisodeScreen` carousel; remove legacy `lb.rs` Shows path if unused (A7) | todo |
| W1315 | 3 | TV page shelves (Q17), uncapped A–Z with letter jump, Pluto by genre, poster + unwatched badge (Q18) | todo |
| W1320 | 4 | Server survey (read-only), then Podman Quadlet units: Sonarr, Radarr, Prowlarr, NZBGet; root folders = Jellyfin paths; Prowlarr → Sonarr/Radarr; NZBGet as download client | todo — needs owner creds for NZB indexer + lookup services |
| W1321 | 4 | Firewall/ports on the server; health checks; restart on boot verified | todo |
| W1325 | 5 | `arr` client crate (Sonarr/Radarr/Prowlarr/NZBGet APIs), LAN discovery, key hand-over during pairing | todo |
| W1326 | 5 | Missing-row Sonarr state chips + "Search this episode" + hero "Queue an update" (Q7, Q13, Q15) | todo |
| W1327 | 5 | **done (first cut)** Settings › Back End Stack page (live health, 6 services; actions) — `mde-media-core/src/arr.rs`, `mde-leanback-app/src/mediamgmt.rs`, `server/arr-stack/`. Was: Settings › Media servers panel: health, versions, queue, disk, last errors, per service; any box can trigger restart-safe actions | todo |
| W1330 | 6 | Movie hero + "Request in Radarr"; search-to-request for shows and movies (Q20) | todo |
| W1335 | 6 | On-screen checks (screenshots of every state, Pluto-only playback) and a key soak on the TV box | todo |
