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
| W1300 | 1 | Pluto VOD through the `/v2` stitcher (A1) | **done** 2026-12-06; test added; real episode decoded headless. Needs a deploy to the TV box and an on-screen check. |
| W1301 | 1 | Pluto episodes keep watched/resume locally (A5) | **done** 2026-12-06: `jf::Progress` in `~/.local/state/mde/vod-progress.json` (resume, watched >=90 %), read by the series page and Pluto play; watched toggles/season/show marks work on Pluto. |
| W1305 | 2 | Full episode list incl. missing | **done, changed source**: Jellyfin 10.10 has no missing-episode feature (checked: server is 10.10.5), so the list comes from TVmaze (`mde-media-core/src/tvmaze.rs`), Jellyfin supplies which exist. Supersedes Q2's "Jellyfin missing eps". |
| W1306 | 2 | Headless series model (hero/list, tabs, focus rules) | **done** `mde-leanback/src/series.rs`, 8 tests |
| W1307 | 2 | GTK view: hero, list, greyed/upcoming rows | **done** `series_view.rs`, seen in rendered PNGs. **Not done:** Ken Burns pan: done 2026-12-06 as a slow scroll of an oversized backdrop (15 fps, 150 s, then still); not seen on the real TV, per-row thumbnails were not checked against real artwork. |
| W1308 | 2 | Row and hero actions | **done**: smart Play, From the start, Mark all watched, Watched toggle, Mark season (Menu), Info toast, Sonarr search (Blue) and Update (hero button). Untested against live Jellyfin writes (rule: no writes to the shared server in tests). |
| W1309 | 2 | End-of-episode return / autoplay-next skipping missing (Q16) | **done** 2026-12-06: with autoplay-next on, an episode rolls to the next one on the server (missing skipped, specials never follow regular); off, playback ends back on the series page, which now reloads after playback. |
| W1310 | 2 | Replace `EpisodeScreen` carousel | **done** (routed to `SeriesScreen`); old file and legacy `lb.rs` Shows path left in place (A7 unchanged) |
| W1315 | 3 | TV page shelves | **done** 2026-12-06: one shelf per first letter (Down = letter jump), "New episodes", Pluto by genre, amber unwatched-count pill in the poster corner (`ShelfCard.badge`). |
| W1320 | 4 | Back End Stack pod on 172.20.0.2 | **done 2026-12-06**: pod `arr` (Sonarr, Radarr, Prowlarr, NZBGet) running, config in `/STORAGE1B/arr-config`, root folders = Jellyfin's, NZBGet as download client, Prowlarr synced. **2026-12-07:** Eweka (NZBGet, login verified) and NZBFinder (Prowlarr, synced to Sonarr and Radarr, test search returns results, no health warnings) are set up. Credentials live in the container config on the server only; nothing was run end to end through a real download. |
| W1321 | 4 | Ports / health / restart on boot | **done** (firewalld is off on the server; units enabled; podman-auto-update timer on).  |
| W1325 | 5 | `arr` client crate, config hand-over | **done** `mde-media-core/src/arr.rs`; config file written on this box |
| W1326 | 5 | Sonarr chips, search episode, hero update | **done** (see W1308) |
| W1327 | 5 | Settings > Back End Stack | **done** incl. server disk/OS-update/container-update status and Home notices |
| W1330 | 6 | Movie hero + Request in Radarr; search-to-request | **done** 2026-12-06: Search lists shows (Sonarr) and films (Radarr) not in the library as Request tiles; OK opens a full-screen request page (poster, year, summary, "NOT IN YOUR LIBRARY"); OK there requests and searches (`request_screen.rs`, 2 tests). Lookups checked live read-only; no request was sent to the real services. Not seen on the real TV. |
| W1335 | 6 | On-screen checks on the TV box + key soak | **partly done** 2026-12-07: with the TV on, the series episode list (season tabs, landscape thumbnails, one-line synopses, runtime and air date, key legend) was seen on the real screen at 1920x1080 (American Horror Stories). Not yet seen on the real screen: hero page, greyed/upcoming rows, request page, poster badge, backdrop drift. `e2e-box.py` 19/19. No key soak. |

Server: `server/arr-stack/mde-container-logs.logrotate` installed as `/etc/logrotate.d/mde-container-logs` on 172.20.0.2 (100 MB cap per container log, copytruncate). Pod restart test run 2026-12-06 (pod-arr.service restart: all four back, APIs answer; the pod unit is enabled and Wants the four container units). A full host reboot was not done because the host also serves Jellyfin, Airsonic and files.

2026-12-07: popups in the upper-right corner now follow one pattern (the Ring Cache one): `cache_widget.rs`, `prowlarr_widget.rs` (indexers, latest search/grab) and `nzbget_widget.rs` (news-server address and port, SSL, connections, queue, speed). They take turns: Ring Cache, then Prowlarr, then NZBGet; each stays 6 s after a change, hidden over video. Seen on the real TV: Prowlarr and NZBGet popups. NZBGet was found paused (downloads and post-processing) and was resumed. The reported "Pluto episode crashed" could not be reproduced (episode plays 30 s on the box's decoder, no core dump, process never restarted); waiting for the show/episode and what was seen.

2026-12-07 (later): hero title logo is scaled to 150 px tall in code (a size request alone only sets a minimum); seen on the real TV with Black Mirror. Episode rows greyed with live Sonarr "Downloading n%" chips seen. NZBGet resumed and its existing queue (Black Mirror) downloaded at 10-30 MB/s over news.eweka.nl:563 SSL. Still not seen on screen: one-episode season layout, Request page.

2026-12-07 (Pluto episode crash, fixed): on the real TV a Pluto episode failed with "Playback error: Couldn't retrieve key for decryption" (legacy `playbin`'s `hlsdemux` cannot handle Pluto's encrypted HLS with separate audio), and the app dropped back to the shows list. Pluto addresses (`.pluto.tv/`) now use `playbin3` (`Player::wants_playbin3`), like live channels; other sources are unchanged. Verified on the box: "10 Puppies And Us" S1E1 plays steadily 80+ s. Found by logging the app state every 250 ms while starting it (the app's stdout goes to tty1, which hid the error).

2026-12-07 (Pluto autoplay-next): Pluto episodes had no series marker, so at the end of an episode nothing followed it. They now carry "Pluto:<show>|season|number" (filled from the show's episode list) and `jf::next_ready` plays the next one on Pluto or Jellyfin; checked live (Episode 1 -> Episode 2), not yet watched through a real episode end.

2026-12-07 (Pluto on demand, hands-off run on the real TV): found and fixed four defects, then watched Cromartie High School roll from Episode 4 into Episode 5.
1. Legacy `playbin` could not fetch Pluto's decryption key -> Pluto addresses use `playbin3` (Player::wants_playbin3).
2. `hlsdemux2` never reports a full buffer, and a non-live stream was paused below 100 % -> position froze -> the stall watchdog restarted the episode from 0 every 20-60 s. Pluto VOD now uses the live hold thresholds (`patient_buffer`).
3. The idle timer was never told a video was playing (`Idle::set_playing` had no caller) -> the screensaver covered a film after 10 quiet minutes. Now set from the 500 ms tick for video that is not paused.
4. Autoplay next never fired: the app's own play paths (`jfplay`, `vodplay`) built the JFPLAY message by hand without `series` (now `Ready::to_message`), and `jf_tick` cleared the now-playing record when playback stopped being active at the end, before `on_video_end` could read it (now left alone while `video_ended()`). A "video ended" line is written to stall.log for diagnosis.
Note: Pluto's real episode lengths differ from the listed minutes (Cromartie 1 listed 12 min, 15.5 min of stream with ad breaks; ep 4 about 6.5 min).

2026-12-07 (Request page seen on the real TV): Search (rail, under "more") typed "fa" on the on-screen keyboard; results show YouTube and a "Request" row (8 shows/films not in the library). OK on "Law of the Devil" opened the request page (poster, "NOT IN YOUR LIBRARY · SHOW", year, summary, "OK Request in Sonarr", "Back Search"). Nothing was requested. Findings: the search lookup runs on the UI thread, so the screen is unresponsive for several seconds after Search; on the request page the NZBGet popup and the mini player overlap the summary text.

2026-12-07 (search + popups): Search lookups (library, YouTube, Sonarr, Radarr) now run on a thread; the screen shows "Searching…" and fills in when they arrive (HostedSearch::tick). The cache/Prowlarr/NZBGet popups are hidden on the request page. NZBGet "Paused" seen once was not a schedule or quota (none set; the log shows no pause since the first start): only a Settings > Back End Stack row pauses it, most likely a stray test key press; it showed "Downloading" again afterwards.
2026-12-07: seen on the TV after the change: the request page shows the whole summary with no popup over it; Search results arrive without freezing the screen. NZBGet briefly showed "Paused" twice more with DownloadPaused false when polled directly 1 min later: a transient flag (no schedule, quota or script of ours sets it); left as observed.
