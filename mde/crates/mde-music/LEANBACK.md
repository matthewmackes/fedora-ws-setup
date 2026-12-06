# Neighbourhood Music — Lean Back guide

Start it with `neighbourhood-music --leanback` (or Ctrl+L inside the app). It remembers the last good server and reconnects by
itself; **Options → Server…** switches servers. Everything below works from a remote; nothing needs a mouse.

## Keys

| Key | Does |
|---|---|
| Arrows | Move. Left/Right on a long list (30+) jump to the next/previous starting letter |
| OK | Open / play. Long-press OK or Menu or Info opens **Options** |
| Back | Up one screen |
| Colour keys | Red Shuffle all · Green Search · Yellow Now Playing · Blue Refresh (labels change per screen and are always in Options too) |
| Channel Up/Down | Next/previous YouTube Music channel; elsewhere they skip like Next/Previous (radio steps station to station) |
| Next / Previous | Skip track |
| Left/Right on Now Playing | Seek (it speeds up when held) |
| Digits | Jump to item N (1–2 digits) |
| Page Up/Down | A page of rows |
| Volume / Mute | System volume, with the on-screen bar |
| Sleep (power key, code 142) | Fade out over 8 s and pause; wake-up (143) resumes |

## Home

Artists · Albums · Playlists · Genres · Liked Songs · Recently played · Radio · Podcasts · YouTube Music · Happening Now
(headlines, alerts, music news from NPR Music, nearby earthquakes and the border waits at the Peace, Rainbow, Lewiston and Whirlpool bridges; OK opens a
reading card — the waits are for cars *entering the US*, as US Customs and Border Protection measures them). Home options add **Jump to the next/previous letter** on long sections.

## Now Playing options (Menu)

Shuffle · Repeat · Like · Show/Hide lyrics · **Output sample rate** (system-wide PipeWire pin; the message says what PipeWire
actually did) · **Headphone crossfeed** (light 700 Hz/4.5 dB, medium 700 Hz/6 dB, strong 650 Hz/9.5 dB) · **ReplayGain**
(off/track/album, from the file's tags) · **Sleep now / Sleep timer** · **Headline ticker over the stage** · **Gapless playback** · **Large text / high contrast** · **Flash limit** · **Full-screen stage** · **Visual
scene** (cycle / automatic) · **Bit-perfect mode** · **Signal path** · EQ… · Maximum volume · Output device… · Queue.

## Honest signal path

The Signal path panel lists each stage from the file to the output and marks the ones that change the sound (resampling, EQ,
crossfeed, ReplayGain, volume). It never says "bit-perfect": the output is the shared PipeWire graph, so it only says whether
the app itself touched the audio. **Bit-perfect mode** switches off the EQ, crossfeed and ReplayGain (and remembers your
choices); it cannot stop other applications or the system mixer.

## Visual Stage

The picture under the title is chosen per track from the music (mood, tempo from the beat, energy) and the Buffalo weather
(National Weather Service, refreshed every ten minutes), and coloured from the album cover. Seventeen scenes: spectrum bars,
mirror, rings, weather particles, weather wash, radial, starfield, tunnel, waves, VU meters, aurora, oscilloscope, weather
tree, spiral, Lissajous, dot grid, and the album wash (the cover blurred across the picture; the weather wash stands in
when a track has no cover). Rain falls, snow drifts, storms shake the tree, night darkens the sky.

**Safety.** Beats are limited to three a second, and the **Flash limit** (on by default) halves how far a beat brightens a
scene. A one-time warning is shown the first time the visualiser starts. With the desktop's animations switched off the
visualiser is hidden entirely.

## Alerts

Severe and Extreme weather alerts, and Moderate lake-effect alerts, show a banner, play a short chime and pull the music down
12 dB for 12 seconds, then restore it unless you changed the volume meanwhile. Each alert is announced once.

## Settings that are remembered

Server · maximum volume · bit-perfect · crossfeed · ReplayGain · flash limit · per-output-device EQ · recent searches. The
output rate is **not** re-applied at start (PipeWire forgets it when it restarts).

## What is not built yet

See `EPIC-LEANBACK-AUDIO.md` and `../WORKLIST.md` (W1000–W1074) for every item and its honest status: gapless/crossfade,
DSD/DoP, offline albums, the AP feed (licence unverified), cover-picture and
data scenes, the scene plug-in folder, high-contrast and large-type options.

## Your own scenes

Drop `*.json` files in `~/.config/neighbourhood-music/scenes/` and restart; they join the **Visual scene** cycle after the
built-in scenes. A scene is a list of layers (`circle`, `ring`, `bars`, `dots`); a value is a number or
`{ "base": 0.1, "energy": 0.3, "beat": 0.05, "bass": 0.2 }`, and `color` is `"accent"` or `[r, g, b]` (0–1).

```json
{ "name": "Pulse", "layers": [
  { "shape": "ring",   "size": { "base": 0.15, "energy": 0.2 }, "alpha": 0.9, "color": [1, 0.6, 0.1] },
  { "shape": "circle", "size": { "base": 0.06, "beat": 0.03 }, "alpha": 0.7, "color": "accent" },
  { "shape": "dots",   "size": 0.3, "alpha": 0.6, "color": [1, 1, 1] } ] }
```

A file with a mistake is reported by name and skipped.

## Checked on screen (1368×768, this machine)

Seen with real key events and a screenshot: Home (Artists grid, every section menu entry, Happening Now tiles); a headline reading
card; an album track list; Options (Home, Now Playing, scrolling window with "n more"); Now Playing idle with the stage; the
stage's weather and cover colouring (gallery images, plus a synthetic cover); full-screen stage; large text; high contrast on
Now Playing and Home; a scene from the scenes folder; the letter jump on the Artists grid; the server list; the queue; the signal
path panel; EQ panel.

**Not seen on screen:** anything that needs a track playing (live visuals, cover colour from a real cover, lyrics, the alert
banner and duck, the gapless switch, the sleep fade), the sleep and alert paths with the real remote, 4K output (the scaling is
covered by tests at 720p/1080p/4K, not by a 4K display), and the Radio and Podcasts sections' playback.

## Format badges

FLAC, ALAC, WAV, AIFF, DSD, MP3, AAC, Opus, Vorbis, WMA, Dolby, DTS, H.264/H.265/AV1, 4K/1080p, HDR10, Dolby Vision, DVD,
Blu-ray, UHD Blu-ray, CD, MKV, MP4 and more get one colour-coded badge across Music (Lean Back and the desktop window) and
Video (Lean Back tiles and the desktop detail page): gold for lossless, a lighter gold ring for hi-res and DSD, grey for lossy,
purple for surround sound, teal for video codecs, blue for picture and discs. They are our own wordmark badges, not the formats'
official logos (most are licensed trademarks). A badge appears only when the server reports the format; nothing is guessed.
The mapping lives in `mde-leanback/src/brand.rs`.

## Polish layer (2026-12-06)

Music-only styles live in `src/leanback/polish.rs` (installed after the shared theme, so Video and Settings keep theirs). Twenty passes: amber-ring focus on rows; rounded art; quiet number column; pill badges; list header with a count and "3 of 14"; cover placeholder note; elapsed / length at the two ends of a thicker progress bar; PLAYING / PAUSED chip; amber UP NEXT caption; quiet queue numbers; toasts as the approved dark panel above the legend; play button halo; two-line titles; Options rows as a compact panel with amber "N more" cues; amber shelf marks and active-tab underline on Home.

To look at every screen with made-up albums (no server, nothing plays): `gtk4-broadwayd :7 &` then `GDK_BACKEND=broadway BROADWAY_DISPLAY=:7 NV_MUSIC_GALLERY=/some/dir cargo test -p mde-music --lib music_gallery -- --nocapture` writes `music-*.png`.
