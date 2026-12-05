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
