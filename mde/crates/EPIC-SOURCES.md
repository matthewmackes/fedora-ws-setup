# EPIC: More sources for Live TV, Movies, TV, Radio and Learn (X-series)

Opened **2026-12-05** from the owner's service list. Already in: **Pluto TV, Tubi, Samsung TV Plus, YouTube** (Live TV guide,
sources tagged PLUTO / SAMSUNG / TUBI). **Removed by the owner:** Plex, Roku. **Not selected:** Hoopla.

The owner asked for up to 10 questions about each service. With 20 services that is a lot, so the questions are asked service
by service in the order below, easiest first. This file records the selection and what is known about getting each one.

| # | Service | Wanted as | How it can be reached (first read, to be verified) | Feasibility | Order |
|---|---|---|---|---|---|
| X1 | **Internet Archive** | Movies/TV library; powers X2 | Open metadata API (`archive.org/advancedsearch`, `/metadata/<id>`) and direct file URLs; no login | Easy | 1 |
| X2 | **Classic Commercials** channel | Live TV channel | A looping, always-on channel built from Internet Archive's vintage-advert collections, scheduled like a guide channel | Easy (needs X1) | 1 |
| X3 | **Library of Congress National Screening Room** | Movies/TV library | loc.gov JSON API (`?fo=json`), public-domain files with direct URLs | Easy | 2 |
| X4 | **PBS Video** | TV library | PBS station live feeds exist in the community feed host; the on-demand site needs its own method | Medium | 2 |
| X5 | **TED Talks** | Learn / library | Public talk pages and feeds with open video and captions | Easy-medium | 2 |
| X6 | **Khan Academy** | Learn | Lessons are YouTube-hosted; would use the YouTube path (English) | Medium | 3 |
| X7 | **Xumo Play** | Live TV | No community feed confirmed; its web player's channel list needs research | Unknown | 3 |
| X8 | **Sling Freestream** | Live TV | Web player, likely a guest session; needs research | Unknown | 3 |
| X9 | **BYUtv** | Live TV / TV | Own app flow; needs research | Unknown | 3 |
| X10 | **RetroCrush, Midnight Pulp, Fawesome, PopcornFlix, Shout! TV** | Movies/TV libraries | Ad-supported web players; each needs its own method; check licensing and ad insertion | Unknown each | 4 |
| X11 | **Dailymotion, Vimeo, Twitch** | Open video / live | Dailymotion and Vimeo have public players/APIs; Twitch live needs an extractor like YouTube's (yt-dlp supports all three) | Medium | 4 |
| X12 | **Kanopy** | Library (library card) | Library-card sign-in and DRM-protected streams | Likely blocked (DRM) | 5 |
| X13 | **Fandango at Home (free), Prime Video (free with ads)** | Movies | Account sign-in and DRM | Likely blocked (DRM) | 5 |

## Rules

- **R-X1 No impersonation.** A source is reached the way its own public site, a published feed, or a maintained open tool reaches
  it (as SlyGuy's add-ons use i.mjh.nz feeds). No private-API token tricks and no DRM circumvention; a DRM service is `blocked`.
- **R-X2 Tagged and mixed.** Live channels share the guide and carry a source tag; library sources appear under Movies/TV with
  the same cards and status badges as the rest.
- **R-X3 English.** YouTube-hosted material (Khan Academy and others) always uses the English path.
- **R-X4 Buffering first.** Every new source plays through the same buffering, stall-watchdog and recovery rules.

## Next

Detailed question rounds, one service at a time, starting with X1/X2 (Internet Archive and the Classic Commercials channel).

## Progress

- **Classic Commercials channel (done, 2026-12-05):** "MBO Classic Commercials", channel 7000 in the Streaming (Live TV) guide, tagged MBO. It plays the local
  commercials library and the MBO transitions in an endless programme (ident, pods of two commercials with a bumper / eyecatch / stinger between, an
  interstitial in the middle) and shows in the playback bar. It appears when `/var/lib/mde-media/commercials` has clips. Source: Prelinger Archives via
  `mde/tools/fetch-commercials.py`. The Internet Archive as a browsable source (X1/X2) is still to do.

## On-demand movies and shows beside Jellyfin (decided 2026-12-05)

Decisions: Tubi, Pluto TV On Demand, Samsung TV Plus on demand and the Internet Archive are wanted under Movies and TV. Movies: one list, your films first, each
with a source badge, in the single-movie pager. A film that is both on your server and on a service is one entry (your copy first, "Also on Pluto"; a key switches).
TV: the same shelves as Jellyfin, a source tag on each poster, service shows added as extra shelves.

What the research found:
- **Pluto**: `service-vod.clusters.pluto.tv/v4/vod/categories?includeItems=true&...` with the boot session token as a Bearer header lists ~20,000 items
  (movies and series, with summary, rating, genre, duration, poster). A title streams from `<stitcher>/stitch/hls/episode/<id>/master.m3u8?<stitcherParams>&jwt=<token>`.
- **Internet Archive**: `advancedsearch.php` (collection `feature_films`, ~30,000 items) and `metadata/<id>` give listing and an mp4 per title.
- **Samsung TV Plus**: the community feed (i.mjh.nz) carries live channels only; there is no on-demand catalogue to add.
- **Tubi**: no public listing endpoint found without an account (the web paths return the site, not data); needs a separate look.

Built so far: the "already on your server" check (`jf::LocalIndex`: title + year, a remake is never mistaken for the original), the ON SERVER badge on Streaming
guide programmes, the "Play your copy / Watch the stream" question before a streamed film, and a bar line with Blue to switch. Not yet: the on-demand catalogues themselves.

### Progress on the on-demand catalogues (2026-12-05)

- Done: Pluto (8,186 films, 3,728 series listed) and the Internet Archive (600 most-watched feature films) are cached on the TV (`vod-titles.json`, refreshed daily) and
  merged into the Movies pager after your own films (10,376 in all). A film you own that is also streaming stays one page, with "Also on Pluto" and a Blue key to
  watch the streamed copy. Verified on the box: the pager lists them; an Internet Archive film plays with the playback bar. Pluto's stream address was verified separately
  (playlist and segments served); a Pluto film was not played on the TV itself.
- Not yet: the TV page (streaming shows as extra shelves; Pluto series need their seasons and episodes fetched), Tubi (no listing endpoint found), and Samsung (live only).
