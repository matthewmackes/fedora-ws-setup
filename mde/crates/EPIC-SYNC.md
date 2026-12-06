# EPIC: Sync and Shared Store (S-series): write back to Airsonic, download once, update everywhere

Opened **2026-12-05** from a 10-question interview with the owner. Build order set by the owner: audits (done), then the
type system + icons + status colours + Live TV guide +15%, then the Movies/TV/Music redesign; this epic follows the Podcasts and
Radio work already shipped and is built in the phases below.

**Goal:** everything the household does on any MDE-Leanback instance is recorded on the Airsonic server (and in one shared store
for what Airsonic cannot hold), and everything fetched from the web is fetched **once** and shared by every device.

## 1. Decisions (owner answers)

| Area | Decision |
|---|---|
| Listening data written back | Scrobbles (play counts and history), now playing, stars (songs, albums, artists), star ratings 1-5; plus **information about the track and artist saved back for future use where possible** |
| Position and queue | Resume positions as **server bookmarks**; the **play queue** (`savePlayQueue` / `getPlayQueue`); played/unplayed flags on podcast episodes; last-opened position in long lists |
| Library edits from the TV | Radio favourites as server stations; create and edit playlists; subscribe to podcasts on the server; **delete played podcast episodes on the server** |
| Generated playlists | New playlists from **cross-referencing listening habits and watch lists** |
| YouTube and local first | While a YouTube playlist plays, **offer to create the same playlist from Airsonic music**; **cross-reference video and audio activity so local media is used first when available**; save that activity or import the playlist from YouTube. A match above a strict threshold **plays the local copy automatically and marks the YouTube item "in library"**; close matches ask once; unmatched items play from YouTube |
| Permission | **Everything automatic.** This replaces rule R-L6 ("writes are asked") of `mde-music/EPIC-LEANBACK-AUDIO.md` for these categories |
| Where extra info lives | A **shared metadata store** (bios, found art, chapters, lyrics, YouTube matches) **plus tags for art and lyrics only** (cover art and lyrics are also embedded in the audio files) |
| Download once | Artwork, logos, artist photos; podcast episodes; album tracks for offline play; metadata lookups (bios, chapters, lyrics, YouTube matches). **Folded into the existing storage tasks, finished with them** (W786 storage cap and auto-cleanup, W1027 offline albums, W1119 `/var/lib/mde-media`, W812 downloads not yet on the cap) |
| Conflicts | **Merge:** furthest position wins, a star anywhere counts, played if played anywhere. Un-starring and "mark unplayed" are explicit actions and are propagated |
| Timing | **Immediately, with an offline outbox that retries** |
| Profile | **One shared household profile.** **Every MDE-Leanback instance on the network stays in sync with the others** (the server is the hub) |

## 2. Rules

- **R-S1 Outbox first.** Every write is queued on disk before it is sent and removed only on success; a server that is down loses nothing.
- **R-S2 Merge, never overwrite.** A sync never moves a position backwards, never removes a star, never clears a played flag unless the viewer asked.
- **R-S3 Fetch once.** A lookup or download is keyed by what it is for (a stable id), done once, stored in the shared store, and reused.
- **R-S4 Deletes are guarded.** Because writes are automatic, a server-side delete (played podcast episodes) happens only for an episode that is finished, not starred, and older than the retention period (default 7 days). The retention period is a setting.
- **R-S5 Honest limits.** Airsonic's API has no free-form fields; anything it cannot hold goes to the shared store. Nothing is claimed as "saved to Airsonic" unless the server accepted it.

## 3. Item table

| ID | Item | Acceptance | Status |
|---|---|---|---|
| S100 | Subsonic write API in `mde-music` backend: `scrobble` (now playing and submission), `star`/`unstar`, `setRating`, `createBookmark`/`getBookmarks`/`deleteBookmark`, `savePlayQueue`/`getPlayQueue` | Each call tested against the real server; errors returned, not swallowed | **done 2026-12-05**: `SubsonicBackend::{scrobble_at, set_rating, create_bookmark, bookmarks, delete_bookmark, save_play_queue, play_queue}` (star and un-star already existed); `cargo run -p mde-music --example sync_probe` runs them against the saved Airsonic and puts things back |
| S101 | Outbox (`mde-media-core`): durable queue, retry with back-off, one worker, survives restart | Kill the app mid-queue; nothing is lost or sent twice | **done 2026-12-05** (`mde-media-core::outbox`, unit-tested: on disk before returning, survives a restart, strict order, back-off, refused entries dropped, newer entry replaces an unsent one with the same key). Not yet connected to the apps |
| S102 | Scrobbles and now playing from the set-top (tracks, podcast episodes, radio songs) at 30 s or half the length | Plays appear in Airsonic "recently played" | **partly done 2026-12-05**: songs played from the Airsonic server send "now playing" at once and the play after 30 s (or half a short song) through the outbox (`sync.rs`, `HostMedia::sync_tick`). Radio songs and podcast episodes from publishers are not sent (they are not Airsonic items) |
| S103 | Stars and ratings: Like key and 1-5 on the remote, shown on cards; existing stars shown | Round trip with the web UI | **partly done 2026-12-05**: Yellow likes / un-likes the song playing and it reached the server and came back off (checked with `sync_probe --starred`); 1-5 ratings checked too: 4 on the TV showed as a 4-star rating on the server (then cleared) |
| S104 | Resume sync: podcast and long-track positions as bookmarks; merge rule R-S2 | Stop on the TV, resume on another device at the same second | **partly done**: long songs (10 min+) save their place every 30 s through the outbox; reading it back to resume is built (2026-12-06): a long song (10 min+) that starts from the beginning seeks to the server's saved place if it is 30 s or more in and not within 30 s of the end (`resume_target`, unit-tested; not tried against a real long song and bookmark). Verified on the box: a queued bookmark was sent after a restart and showed on the server |
| S105 | Play queue sync between instances | A queue started on one instance continues on another | **done 2026-12-05** for the TV: the queue, the song on and the position are saved to the server every 30 s (and when a song starts); Music shows "Pick up where you left off" from the saved queue and OK carries on from there. Checked: after playing, `sync_probe --queue` shows the TV's 100-song queue at the right song and position; the card appeared and resumed the saved song. The desktop Music app does not read it yet |
| S106 | Podcast state: played flags both ways; server-side download of each episode (`downloadPodcastEpisode`); play the server's copy; retention delete (R-S4) | Episode downloaded once; second device does not touch the publisher | **partly done 2026-12-06**: guarded retention sweep every 6 h (see EPIC-CACHE; `sync_probe --retention-dry` read 33 episodes). Played flags (owner: shared store) are mirrored into the shared metadata store and merged from it (played anywhere counts, an explicit un-play wins; `merge_played`, tested); other devices only share them once that file is on a shared folder. Not yet: the download trigger from the TV, playing the server's copy |
| S107 | Library edits from the TV: radio favourites as server stations (`createInternetRadioStation`), playlists (`createPlaylist`/`updatePlaylist`), podcast subscriptions (`createPodcastChannel`) | Each change is visible in the Airsonic web UI | **partly done 2026-12-06**: Red on a radio station saves it as a server station (not for ones that already came from the server), and Red on an album/artist page saves it as a playlist ("<name> (MDE)"); both go through the outbox. Built; neither was sent to your server (no delete call to undo a test), so they are untried against it. Red on a podcast show (the shows row) subscribes your server to its feed (built; not sent to your server, since it would make the server download episodes). Not yet: editing a playlist |
| S108 | Shared metadata store (one SQLite file served from the server host or shared folder) for bios, art found, chapters, lyrics, YouTube matches; all MDE apps read and write it | A lookup done on one device is not repeated on another | **partly done 2026-12-06**: `mde-media-core::metastore` (SQLite, `(kind, key) -> JSON`, expiry, remembered misses, `get_or_fetch`; tested incl. two connections on one file). Podcast chapters now use it (an episode is looked up once; checked on the box: the file was created and a lookup recorded). Bios, lyrics, artwork and YouTube matches do not yet, and it is not on a shared folder |
| S109 | Embed cover art and lyrics into audio tags (art and lyrics only); safe write (temp file and rename; never on a file that is open or read-only) | `ffprobe` shows the art and lyrics; Airsonic rescans them | **partly done 2026-12-06** (owner: yes, with the off switch): `mde-media-core::tagwrite` adds art and lyrics only where the file has none, tags a copy then renames it over the original, skips read-only or just-changed files, and stops when the file `tag-writing-off` exists in the MDE data folder. Tested on a generated MP3. Not used by any app yet (the TV only streams and holds no files; the desktop Music app would call it) |
| S110 | Shared artwork and logo cache across the TV, desktop Music and Video (one directory, one key scheme), under the storage cap | One download per image across apps | **partly done 2026-12-06**: all three apps now use one folder, `~/.cache/mde/web-art` (`ImageCache::shared`), with the same key scheme, and still read each app's older folder (816 pictures on the TV box were found there, not re-fetched). Unit-tested; the TV box was checked to start and load pictures. The folder is kept within 600 MB at start-up, oldest pictures first (`ImageCache::trim`, unit-tested) |
| S111 | YouTube to library matching: fuzzy artist+title+length; auto-play local above the threshold; mark "in library"; offer an Airsonic playlist from the YouTube one; import a YouTube playlist | Playlist of 20 plays the local copy of those that match | **partly done 2026-12-06**: the matcher is built and tested (`mde-media-core::libmatch`: title, artist and length score; 0.90 and up plays local, 0.70 and up asks, under that plays YouTube; a length more than 10 s off never matches). Not yet connected to YouTube playback, the "in library" mark, or playlist import |
| S112 | Generated playlists from listening habits and watch lists (cross-referenced across audio and video activity) | Playlists appear on Home and in Airsonic with a plain "why" line | todo |
| S113 | Instance-to-instance sync: every MDE-Leanback on the network converges through the server (S100-S108) | Two boxes show the same state within seconds | todo |
| S114 | Storage tasks finished with this epic: W786 cap and auto-cleanup, W1027 offline albums (badge, progress, limit), W812 downloads onto the cap, W1119 real Btrfs path | The cap evicts the shared cache oldest-first | todo |
| S115 | Settings: write-back status (last sync, outbox size), retention period, "Guest, do not record" off by default | Visible and correct | **partly done 2026-12-05**: Settings > Storage shows "Sync with Airsonic" (the last thing it did; seen on screen 2026-12-06). Not yet: retention setting, guest switch |

## 4. Open points to confirm with the owner

- **Deleting on the server is automatic** (decision above), so R-S4 sets safe defaults (finished, not starred, 7 days). Say if the delay should be different or deletes should wait for a confirmation.
- **Writing tags into audio files (S109)** changes the owner's files; only art and lyrics, and only by safe replace. A switch to turn it off is provided.
- The Airsonic login used is the shared `admin` account; a dedicated service account is safer for a TV.

## 5. Notes from building S100

- The probe once overwrote the server's saved play queue: Airsonic refuses an empty `savePlayQueue` ("Current track is not included in play queue"), so a queue cannot be cleared through the API. The probe now leaves any saved queue alone and only tries one when none is saved.
- Airsonic keeps whatever `current` it had if none is sent, so a queue must always name a current track that is in the list.
