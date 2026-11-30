# EPIC: Audiophile Lean Back for Neighbourhood Music (W1000-W1099)

Opened **2026-11-29** after a 100-question multiple-choice interview with the user (Q1-Q100). This file is the build spec; the
item table below is mirrored in `../WORKLIST.md` (same IDs). It continues `mde-music/src/leanback/` (a small Lean Back today:
Music Home, lists, Now Playing, options, search keyboard) and `../mde-video/EPIC-WNY-NOW.md` (the radar console whose
weather, alert and news code is shared here).

**Goal:** a world-class audiophile 10-foot experience for a living-room TV + hi-fi, covering **every** music service, with a
**Visual Stage** that picks visuals by music type, tempo and mood and weaves in the WNY Now weather, alerts and news.

**Process (Q98, Q99):** items are built and committed as they are finished, each tested and screenshot-checked through a demo
flag; **install and push happen once, at the end (M5)**. Build order is **breadth first (Q85)**. Status key: `todo` ·
`partial` · `verify` · `done` · `blocked`.

## 1. Decisions

| Area | Decision (question) |
|---|---|
| Room, users | Living-room TV + hi-fi (Q1); balance of sound and visuals (Q2); 5k-50k tracks (Q3); household, **one shared profile** (Q4, Q65) |
| Constraints | **None** (Q100): desktop Music, Video and WNY Now may change; shared code is moved, not copied |
| Output | Several output kinds (Q5); **device list in Settings** (Q6); **explicit bit-perfect mode** (Q7) where DSP is off and shown off (Q37) |
| Rate / depth | **Fixed output rate**, 44.1/48/96/192 kHz (Q8, Q9); highest-quality resampler (Q10); auto bit depth (Q11); **native or DoP DSD** (Q12) |
| Playback | **Sample-accurate gapless** (Q13); crossfade off by default, never on albums (Q14); ReplayGain off by default, track/album option (Q15); software + hardware volume with a **safe cap** and dB OSD (Q16, Q59) |
| Formats, cache | FLAC/ALAC, WAV/AIFF, MP3/AAC/Opus (Q17); transcode only if the device cannot decode (Q18); **cache the whole album** (Q19); **offline albums** (Q20) |
| Signal path | Live detailed path view (Q21); format + resolution badges (Q22); meters: peak/true-peak, spectrogram (Q24); the displayed path is the proof of bit-perfect (Q97) |
| DSP | Full **parametric EQ** in Lean Back (Q33); crossfeed + headphone profiles (Q35); EQ/DSP **per output device** (Q36); plain bypass A/B (Q38); no dynamics, no loudness contour, no room correction (Q34, Q39, Q40) |
| Services | Jellyfin + Subsonic/Navidrome, Radio, Podcasts, YouTube Music (Q45); Home = **Now Playing first** (Q46); taste-based For You + Instant Mix (Q47); full queue screen (Q48) |
| Radio / YTM | **Channel Up/Down changes station** (Q45); YTM channels = favourite mixes and charts (Q49); full-screen visual-first tuner (Q50); digits tune a channel number (Q51); ICY now-playing, logos, codec/bitrate (Q52) |
| Podcasts, lyrics | Resume, skip -15/+30, speed + sleep timer, chapters (Q53); synced large-type lyrics on the Stage (Q54); credits/personnel/label/catalogue (Q55) |
| Browsing | A-Z jump rail + accelerating scroll (Q41); ~~composer/work/performer for classical (Q42)~~ (removed by the owner, 2026-11-30); on-screen keyboard + type-ahead (Q43); immersive art-first album page (Q44); artist page: bio, top tracks, discography, similar, radio (Q56) |
| Visual Stage | Auto scene choice with manual override (Q25); mood from tags first then in-app audio analysis (Q26); beat-synchronous (Q70); moods Calm/Ambient/Classical, Upbeat/Dance/Pop, Jazz/Acoustic/Vocal (Q71); **20+ scenes, plug-in folder of GLSL + JSON** (Q31, Q72); families: classic, generative, art-led, data scenes, **Happening Now** (Q69) |
| Weather in visuals | Radar loop backdrop, weather overlay, aircraft trails, whole WNY map scene (Q27); condition gradients, precipitation particles, day/night tint, temperature as colour temperature, **weather-representing fractals** (Q29); **music leads, weather tints** (Q30) |
| Happening Now | **One shared page across Music, Video, WNY Now** (Q74): headlines (WIVB, WKBW, NPR, **AP**), local items (border waits, flights, quakes), music news (Q73); in-app headline + summary (Q76); optional ticker over any scene (Q75) |
| Alerts | Severe/Extreme + **Moderate lake-effect** (Q77): banner + chime, **duck music about 12 dB** then restore (Q28, Q78) |
| Input | Fixed colour-key meanings (Q57); Menu = one panel (Q58); the user's remote has no Home/Menu/colour keys, so **Guide/Info/digits are shortcuts** (Q61); long-press OK = play now (Q62); large detailed OSD (Q63); Left/Right seek with acceleration, FF/RW skip (Q60); no phone remote (Q64) |
| Power, cast, screen | Sleep timer + fade, power keys 142/143 = pause/standby (Q67); cast to any Chromecast/DLNA/AirPlay with groups (Q66); screen always on (Q68); ambient mode when paused (Q91); desktop Stage tab + fullscreen window (Q92) |
| Safety, access | **Audio never glitches, visuals yield** (Q79); real-time audio priority, large buffer in bit-perfect (Q80); 60 fps + quality ladder (Q32); high contrast, large type, reduced-motion (Q81); first-use photosensitivity **warning** (Q82; see R-L2); 720p-4K auto scale (Q83); one dark theme tinted by day/night and artwork (Q84) |
| Engineering | New shared crate **`mde-stage`** (Q86); **wgpu** into a texture handed to GTK (Q87, Q90); **GSK fallback** scene set without wgpu/Vulkan (Q89); deterministic demo harness: scene snapshots + frame-time budgets (Q88) |
| Data | Per-track BPM/energy/mood cached in the history DB (Q93); tempo/energy/mood sorting and mixes (Q94); server scrobble only (Q95); high-res art, local cache, colour extraction (Q96) |

## 2. Rules (carried over from the video/WNY Now epics)

- **R-L1 Remote first.** Every action is reachable with arrows, OK, Back, Menu/Guide/Info, digits and channel keys. Colour keys are shortcuts, never the only route.
- **R-L2 Flash safety.** Beat-synchronous scenes ship with a first-use photosensitivity warning (the user's choice). A global flash cap, **default on and switchable**, is recommended and listed in the spec; it is not removed silently.
- **R-L3 Audio first.** The audio thread and output are never starved by visuals: the quality ladder (`cameras/perf.rs` `Ladder`) drops visuals before audio.
- **R-L4 Nothing faked.** An unknown value is shown as unknown; inferred values are labelled as inferred; a source that cannot be verified is `blocked`, never guessed.
- **R-L5 Honest signal path.** What the signal-path view shows is what the pipeline does (measured from the actual caps), including any resampling, DSP and the volume stage.
- **R-L6 Reads are free, writes are asked.** Nothing is written to the user's servers (tags, playlists, ratings) without an explicit action.

## 3. Item table

M0 spec · M1 services (breadth first) · M2 audio chain · M3 `mde-stage` + Visual Stage · M4 Happening Now + alerts · M5 polish + release.

| ID | M | Item | Acceptance | Status |
|---|---|---|---|---|
| W1000 | M0 | This spec + worklist rows | File exists; rows mirror the table | done |
| W1001 | M1 | Reconnect to the last good server when Lean Back opens with none (retry loop in `leanback/view.rs`, reuse `shell.rs` `reconnect_server`/`activate_server`/`places::startup_server`) | Cold `--leanback` fills Home with no sign-in step; test for the retry | verify |
| W1002 | M1 | Settings panel in Lean Back: Server choice + Connect, output device later | Panel opens from Blue/Guide/menu; Connect switches server; Harness test | verify |
| W1003 | M1 | Home = Now Playing first with shelves (Continue, For You, New, Radio, Podcasts) | Home shows what is playing then shelves; D-pad reachability test | todo |
| W1004 | M1 | Liked Songs + Recently played lists (`taste`, `History::recent`) | Both open as track lists and play | partial |
| W1005 | M1 | For You + Instant Mix from any track/artist (`home_shelves`, `made_for_you`, `instant_mix`) | Menu entry starts a mix; test on a fake backend | todo |
| W1006 | M1 | Radio tuner: stations, Channel Up/Down, digit tuning, favourites, ICY now-playing, logos, codec/bitrate | Channel keys change station; digits tune; metadata shown; Harness tests | partial |
| W1007 | M1 | YouTube Music channels (favourite mixes + charts/moods) on Channel Up/Down, merged search | Channel keys step mixes; search merges (`unify`) | partial |
| W1008 | M1 | Podcasts: shows, episodes, resume, skip -15/+30, speed, sleep timer, chapters | Resume position restored; speed/sleep from remote; tests | partial |
| W1009 | M1 | Artist page: bio, top tracks, discography, similar, radio | Opens from an artist tile; actions work | partial |
| W1010 | M1 | ~~Classical views: composer / work / performer grouping~~ | Removed by the owner on 2026-11-30 | removed |
| W1011 | M1 | Full queue screen: reorder, remove, save as playlist | Edits apply to the real queue; Harness tests | partial |
| W1012 | M1 | Library navigation at 5k-50k: A-Z jump rail, filters, accelerating scroll, cached lists | Jump to a letter in two presses on 50k fixtures | todo |
| W1013 | M1 | Search: type-ahead suggestions, recent searches, albums/artists/tracks merged | Suggestions appear as you type | partial |
| W1014 | M1 | Immersive art-first album page; credits view (personnel, label, year, catalogue) | Album opens art-first; Info shows credits | todo |
| W1015 | M1 | Cast: Play on... with groups (Chromecast/DLNA/AirPlay) | Devices listed; group start; stop | todo |
| W1020 | M2 | Output device list + per-device settings store | Device chosen from the remote; remembered | partial |
| W1021 | M2 | Bit-perfect mode (DSP off, volume at unity, exclusive where the device allows) | Mode on shows path with no DSP; test with a generated file | partial |
| W1022 | M2 | Fixed output-rate menu + best-quality resampler; auto bit depth | Rate applied; path shows resampling | todo |
| W1023 | M2 | DSD: native or DoP | DSD file plays to a capable sink; path says DoP | todo |
| W1024 | M2 | Sample-accurate gapless (replace auto-advance in `player/mod.rs`) | Boundary test with generated files, zero-sample gap | todo |
| W1025 | M2 | Crossfade (off by default, never on albums); ReplayGain off by default, track/album | Settings; album never crossfades | todo |
| W1026 | M2 | Safe volume: software + hardware, cap, dB OSD | Cap enforced; OSD in dB | partial |
| W1027 | M2 | Whole-album cache + offline albums; transcode only when the device cannot decode | Offline album plays with the server off | todo |
| W1028 | M2 | Signal-path model and view | Path built from real caps; Info shows it | partial |
| W1029 | M2 | Quality badges on tiles and lists | FLAC 24/96, DSD64, MP3 320 badges | partial |
| W1030 | M2 | Parametric EQ in Lean Back (bands, Q, gain) per output device; plain bypass A/B | Edit with the remote; per-device recall | partial |
| W1031 | M2 | Crossfeed + headphone profiles | Level control; profile applied | todo |
| W1032 | M2 | Meters: peak/true-peak and spectrogram | Values correct on test tones | todo |
| W1033 | M2 | Audio safety: real-time priority, large buffer in bit-perfect, underrun counter | Counter shown; stays 0 under Stage load | todo |
| W1040 | M3 | New crate `mde-stage` (scene trait, canvas, shared theme, perf ladder) | Music, Video and WNY Now build against it | partial |
| W1041 | M3 | wgpu renderer into a GTK texture, GSK fallback | Spike on the T480 first; fallback works without Vulkan | partial |
| W1042 | M3 | Audio analysis: BPM, energy, mood; cached in the history DB | Tests with synthetic tones; cache hit skips analysis | partial |
| W1043 | M3 | Scene chooser: tags first, then analysis; manual override | Deterministic choice per fixture; override key | partial |
| W1044 | M3 | Scene plug-in loader (GLSL + JSON folder) | A dropped scene appears without a rebuild | todo |
| W1045 | M3 | 20+ scenes: classic, generative, art-led, data | Each has a snapshot and a frame budget | partial |
| W1046 | M3 | Weather-driven styling: gradients, particles, day/night, colour temperature, weather fractals | Style follows a fixture report; music leads | partial |
| W1047 | M3 | WNY scenes in the Stage: radar backdrop, overlay, aircraft trails, whole map | Moved from `ui/wnynow` into the shared crate | todo |
| W1048 | M3 | Synced lyrics overlay, large type | Readable at 3 m; follows the track | todo |
| W1049 | M3 | Ambient mode (paused) | Weather/time-driven scene when nothing plays | todo |
| W1050 | M3 | Desktop Stage tab + fullscreen window on the same engine | Desktop shows the same scenes | todo |
| W1060 | M4 | Happening Now: shared page (Music, Video, WNY Now) with headlines, local items, music news | One page, three entry points | todo |
| W1061 | M4 | AP feed (source and licence verified first) | Verified, or `blocked` with the reason | todo |
| W1062 | M4 | Headline + summary cards in-app; optional ticker over any scene | Cards readable; ticker toggle | todo |
| W1063 | M4 | Alerts in music: Severe/Extreme + Moderate lake-effect, banner + chime, duck ~12 dB then restore | Ducking test on the volume path | todo |
| W1070 | M5 | Accessibility: high contrast, large type, reduced-motion; photosensitivity warning (+ flash cap, default on) | Reduced-motion calms every scene | todo |
| W1071 | M5 | Remote map for this remote (Guide/Info/digits as shortcuts; power keys 142/143 = fade + pause/standby) | `keymap.json` shipped; test per key | todo |
| W1072 | M5 | Display scaling 720p-4K for type and effects | Snapshots at 720p/1080p/4K | todo |
| W1073 | M5 | Docs, screenshot list, credits, full screenshot pass | Every state screenshot-checked | todo |
| W1074 | M5 | **One release**: build all, install locally, commit, push | Installed, committed, pushed | todo |

## 4. Risks

- **R-1 wgpu on the T480 (UHD 620)** needs Vulkan (ANV); dmabuf import into GTK may need a CPU-copy fallback. Spike first (W1041).
- **R-2 Sample-accurate gapless + bit-perfect/DoP** needs a replacement for auto-advance and exclusive device access (PipeWire/ALSA); confirm on the real DAC/HDMI path.
- **R-3 AP feed:** AP has no free public RSS; verify source and terms first, else `blocked`.
- **R-4 Photosensitivity:** the user chose a warning only; the default-on flash cap is recommended.
- **R-5 A server that needs a password** is reconnected from the desktop once; typing passwords on the TV can be added later.
