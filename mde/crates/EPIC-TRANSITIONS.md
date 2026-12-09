# EPIC: Transitions (T-series): bumpers, idents, interstitials, eyecatches and stingers

Opened 2026-12-05 from a 10-question interview.

| Decision | |
|---|---|
| Types | Bumper, ident (station ID), interstitial, eyecatch, stinger: one of each per transition |
| Where | YouTube commercial breaks; between YouTube videos; Live TV channel changes; between podcast / movie / TV items; media-to-media transitions generally |
| Running order | Fixed: ident, bumper in, commercials, bumper out, eyecatch, stinger, then the video. (Interstitial sits between two commercials.) |
| Live TV channel change | Stinger + ident |
| Source | Both: generated retro set (base) mixed with public-domain archive clips |
| Library | 20 of each type = 100 clips |
| Length | Let the clip decide |
| Skip | The Skip bubble shows for commercials; clips under 6 s just play |
| Sound | Normalised to the commercials' loudness; music and voice kept |
| Branding | "MBO", Mackes Box Office |
| Look | Retro broadcast: colour bars, slides, scanlines, simple synth tones |

Tools: `mde/tools/make-transitions.py` (generates the retro set with ffmpeg into `/var/lib/mde-media/transitions/<type>/` with `index.json`).

## Added by hand

- 2026-12-05: three Gemini-generated 10 s clips from `~/Downloads` (two neon-city, one "MBO Mackes Box Office - Technical Difficulties") added to the
  **stinger** set, each as a loudness-normalised copy and as the untouched original (six entries). `tools/add-transition.py` does this for any clip.
- The 100 generated clips stay in the library with them (106 in all on the test box).
- Break order in the app: ident, bumper, commercial, interstitial, commercial; then, once the video is ready, bumper, eyecatch, stinger, video. A video
  that is already loaded gets a stinger only. Live TV channel changes play a stinger and an ident before the stream (Skip cuts it short). Not yet: podcast / movie / TV item changes.

## Replaced 2026-12-09: nature clips (owner, 10 questions)

Commercials, bumpers, interstitials, eyecatches and stingers are gone. Between media the app plays the MBO ident and **one** nature clip
(15-45 s, hi-def, music bed instead of the original sound, no on-screen text), shuffled with no repeat until every clip has played.
Skip with OK/Back; Settings > Display > "Nature clips between videos" turns it off. Live TV channel changes play the ident only; favourites
start at once. A clip is shown only where something has to load: a YouTube video that is not yet resolved (the video starts the moment the
clip ends), or a Jellyfin film/episode (the first 24 MB of the stream are fetched in the background during the clip). Media that is already
ready starts at once. The MBO channel is now "MBO Nature".
Library: `tools/fetch-nature.py` (NASA + Wikimedia Commons public domain/CC0 with no key; Pexels/Pixabay with a free key in `/etc/mde-tv/nature.env`),
5 GB cap, in `/var/lib/mde-media/nature`; idents from `tools/make-transitions.py`. The installer's first-boot service builds both.
**Limit:** the warm-up primes the server and connection; the player itself still starts buffering when the clip ends.
