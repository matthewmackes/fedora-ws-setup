# EPIC: Caching and instant channels (C-series)

Opened 2026-12-05 from a 25-question interview. **Goal (owner): favourite channels load instantly.** Build order: ALL (instant start first in practice, then widget, recording, Caching page, archive).

## Decisions

| # | Area | Decision |
|---|---|---|
| Q1-4 | Home widget | Upper right of Home, always shown, in the approved dark panel look ([[leanback-ui-look]] / EPIC-PLAYBAR). Disk bar split by kind (Jellyfin/Airsonic media, cached by us, other, free) with numbers, plus one line per running job (title, %, speed) and a queued count. Focusable: Up from the top of Home, OK opens Settings > Caching |
| Q5 | Sources | Live TV favourites (recorded programmes), YouTube followed channels, and a **Record button on all content not served by Jellyfin or Airsonic** |
| Q6 | "Not on the servers" | Reuse the local match per kind: films title+year and shows by title against Jellyfin; songs and podcasts by artist+title / show+episode against Airsonic |
| Q7 | YouTube | Latest N per followed channel, best English up to 1080p |
| Q8 | DRM and ads | Never touch DRM; **cut ad breaks where the stream marks them**, otherwise keep as aired |
| Q9-12 | Instant start | Hot buffer + recorded programme. Picture within **1 second** of OK on a favourite. Warm only the channels **before and after the one on**, in both the favourites list and the full guide. Warm data is a **disk ring buffer per channel** (about 30-60 s) |
| Q14-16 | Running | Any time, always yielding to playback; automatic share, never above 50 % of the link; up to **4** jobs at once plus the warm buffers |
| Q17-20 | Caching page | New **Caching** page in Settings: status, rules per source (on/off), schedule/limits, queue (reorder, pause, resume, cancel, "now" priority), history of finished and failed jobs, and the **status of copying to Jellyfin for archive**. Record button on cards, guide cells and the player bar (only for items not on Jellyfin/Airsonic). PIN only for deleting or clearing |
| Q21 | Archive | Copy to Jellyfin **only on a button press** ("Archive to Jellyfin") |
| Q22 | Quality | Best available stream **capped at 1080p**, stored as-is (no re-encode), English audio |
| Q23 | Eviction | Under the disk-cap setting: archived first, then watched, then oldest unwatched; never an item being watched or marked keep |
| Q24 | Alerts | Widget and history only (red dot on the widget for a failure); no pop-ups |

## Widget behaviour (owner, 2026-12-05, 5 questions): it slides in and out on every screen as activity dictates

Replaces "always shown" (Q2). **Slides in** (from the right edge, upper right, inside the safe area; never over the playback bar or mini player) when: a job starts, finishes or fails; free disk is low; anything is actively caching (stays while jobs run); or the viewer calls it in with a key. **Stays 6 seconds** after the last change, then slides out right. **Over full-screen video, a commercial break or the buffering cover it stays hidden**, except for a failure or low disk. **Never takes focus**: the call-in key is Stop when nothing is playing (a second press opens Settings > Caching).

## Items

| ID | Item | Status |
|---|---|---|
| C1 | Warm start: pre-resolve and ring-buffer the neighbouring channels; first frame under 1 s | **done 2026-12-06**: favourites persist and tune with no intro; the channel on and the ones before and after it (favourites and guide, up to 5) are buffered as a rolling minute of the best stream up to 720p and served to the player by a local web server (`mde-media-core::hlsring`, `warmring.rs`). Measured on the box: the player reaches "playing" in 0.30 s from the buffer against 1.7-2.1 s from the service. Deliberate change: the buffers live in the runtime directory (memory-backed), not on disk, because a few channels buffered all evening would write many gigabytes a day; they stop after 5 minutes without a tune. AES-128 channels (such as A&E Crime 360) are buffered too, with their key line passed on to the player; copy-protected streams (SAMPLE-AES, DRM key formats) are refused. 0.52 s measured for such a channel. Seen on screen 2026-12-06: with the neighbouring channels starred, Channel Up showed the new picture (banner included) within about a second, no intro. The first tune of a channel still starts from the service, the next ones from the buffer |
| C2 | Cache engine (job queue, recorder, 4 workers, bandwidth share, yield to playback) | **partly done 2026-12-05**: queue/eviction core (`mde-media-core::cachejobs`, tested) and the worker (`cachework.rs`: yt-dlp / gst-launch / curl, progress, pause, cancel, one job while playing, eviction after each finish, inbox folder for requests). Tried on the box: a 32 MB archive.org file downloaded fully and the queue showed Done; a bad address showed Failed with the reason. Live recording (gst-launch) and YouTube not yet tried; ad cutting and a measured 50 % bandwidth share not done |
| C3 | Home widget | **partly done 2026-12-05**: `cache_widget.rs` slides in from the right on every screen (disk bar, running jobs, waiting count, red dot for failures), the show/hide rules are unit-tested, hidden over video except failures and low disk. Seen on the box on Home showing a failed job and the disk (30 GB free of 53 GB). Stop (when nothing plays) calls it in. Not yet: the disk bar splits Jellyfin/Airsonic media from other (shows cache, other, free), and it was not seen sliding out on screen |
| C4 | Settings > Caching page | **partly done 2026-12-05**: a Caching category in Settings (between Storage and Privacy) shows status, disk, Pause/Resume all, Try failed again, Delete saved copies (PIN), and one row per job whose OK pauses, resumes, retries or marks keep. Seen on the box. The list now refreshes itself every half second while the page is open (built; could not be seen on screen, the box stopped giving usable screenshots). Not yet: no reorder / "now" priority / per-source switches / schedule or limit settings / archive status, and the action rows were not pressed on screen |
| C5 | Record button (cards, guide, bar) with the not-on-servers rule | todo |
| C6 | Favourite-channel recordings from the guide; YouTube latest-N | **partly done 2026-12-05**: every 30 min the TV schedules the next 6 h of programmes on starred channels (not films you own, 5 min to 4 h), and keeps the newest N unwatched non-Short, non-live videos of each followed YouTube channel (`youtube-latest-n` beside the queue, default 3, 0 = off; `autorecord-off` stops all of it). Seen on the box: 8 of 12 YouTube videos downloaded; the rest failed (format not offered, live events not started yet, two with a file error). A tried item is not queued again. Not yet: Pluto programmes repeat each run (their stream address changes per session), and matching YouTube videos against your Airsonic music |
| C7 | Ad cutting where marked; 1080p cap | **done 2026-12-05** for HLS recordings (CUE-OUT/IN and SCTE-35 markers; the 1080p cap picks the best stream not taller than 1080; copy-protected streams refused); a 30 s Tubi test recorded 15.5 MB. YouTube is capped at 1080p by the format choice but the android client mostly offers 360p |
| C8 | Archive to Jellyfin (button) and its status | **parked by the owner 2026-12-06**: skip archiving for now (no library path given); the disk bar split of Jellyfin/Airsonic media is parked with it |
| C9 | Eviction under the disk cap | todo |
