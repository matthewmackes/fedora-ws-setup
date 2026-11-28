# Neighbourhood Video (`mde-video`)

Netflix-style GTK4 video client for **Jellyfin** on your network. The video twin of
Neighbourhood Music: it finds servers through Network Neighbourhood, shares its
Jellyfin client, history, EQ, MPRIS and control-API code with Music via `mde-media-core`,
and plays through GStreamer into a GTK4 paintable.

## Features (what works today)

- Server picker from Network Neighbourhood (saved + discovered, over D-Bus) plus manual add
- Sign-in once; the token is stored 0600 and reused, a revoked token falls back to the password
- Home: rotating hero billboard, Continue Watching, Next Up, My List, Recently Added per library
- Title pages (cast, genres, media chips, similar), series → seasons → episodes, search
- Playback: **Direct / Auto / Transcode** with a bitrate cap, Auto picks from what *this machine* can decode
  (`profile.rs` probes GStreamer; software decoders are capped at 1080p so 4K transcodes instead of stuttering),
  automatic fallback to a server transcode if direct play fails
- Resume prompt, watched sync, progress reports every 10 s; reports queue offline and replay in order
- Audio/subtitle track menu with preferred-language defaults (forced / always / off), audio-description preference
- Skip Intro / Credits from the server's media segments, autoplay next episode
- **Live tab:** free Pluto TV channels (ads included, see below) with now-playing, search and categories; channel up/down with PageUp/PageDown
- **Cast to a Chromecast TV** from the player (found by mDNS, hand-off at the current position, TV controls, stop); the server transcodes to a Chromecast-safe stream when needed
- **Server tuning on demand** (Settings → Server, and offered the first time it would help, e.g. HDR with tone-mapping off): audits Jellyfin's transcoding settings and proposes tone-mapping, throttling and more, with a backup and Undo. Nothing changes until you confirm
- **Cast straight from your server:** to Chromecast TVs and to other Jellyfin clients. The device streams from Jellyfin directly; this app is only the remote and refuses to relay media
- Night mode (compressor), shared `nmeq` EQ in the audio chain, fullscreen, Picture-in-Picture window
- MPRIS2 (media keys, taskbar now-playing) and an HTTP control API on **127.0.0.1:3848**

Keys: `Space/K` play-pause · `←/→` or `J/L` ∓10 s (Shift ∓60) · `↑/↓` volume · `M` mute · `F` fullscreen ·
`N` next episode · `P` PiP · `C` cycle subtitles · `I` playback stats · `Esc` back.

## Build / install

```bash
cd mde/crates
cargo build --release -p mde-video
sudo ../data/neighbourhood-video/install.sh      # or PREFIX=~/.local for a user install
```

Binary: `neighbourhood-video`. Runtime packages: see `mde/data/neighbourhood-video/REQUIRES.txt`.

## Control API

`GET /status`, `POST /play|/pause|/toggle|/next|/previous`, `POST /seek/<secs>`, `POST /volume/<0-2>`.
Bound to `127.0.0.1` by default. `NV_CONTROL_BIND=0.0.0.0` opens it to the LAN, and then set
`NV_CONTROL_TOKEN=<secret>`: peers off the loopback must send `Authorization: Bearer <secret>`.

## Tests

```bash
cargo test -p mde-video                                   # 112 unit tests, no network or display needed
# Live, read-only checks against a real Jellyfin server (skipped when unset):
NV_LIVE_JELLYFIN=http://host:8096 NV_LIVE_USER=name NV_LIVE_PASS_FILE=/path/to/file \
  cargo test -p mde-video --test live_backend -- --test-threads=1
```

The live tests only issue GET requests plus `PlaybackInfo`, then log out (revoking their own token). They never write
watched, favourite or progress state.

Debug builds only (compiled out of release): `NV_DEV_PASSWORD_FILE` auto-signs in to the first saved server,
`NV_DEV_PLAY=1` auto-plays a movie, `NV_DEV_NO_REPORT=1` suppresses all progress/watched writes during such a run.

## Live tab and Pluto TV

The Live tab lists Pluto TV channels. It contacts pluto.tv only when you open it, and Settings → Live can switch it off.
Pluto is a free, ad-supported service: streams are requested with ads on and they play. The client id is a random
UUID per session and nothing about you is sent; the location parameters Pluto derives from your connection go back
only to Pluto and are never logged. These are Pluto's unofficial web endpoints, so they can change, and the channel
line-up varies by region.

## Hardware decode on Intel

Neighbourhood Video uses VA-API decoders when GStreamer exposes them (`vah264dec`, `vah265dec`, …). On Fedora the
stock `libva-intel-media-driver` omits H.264/HEVC; install `intel-media-driver` from RPM Fusion nonfree, then check
`vainfo | grep -E "H264|HEVC"`. Until then those codecs decode in software and 4K files transcode on the server.

Licensed under the GNU Affero General Public License v3 or later.

## Lean Back (remote-first 10-foot UI)

Press `Ctrl+L`, the remote's Home key or the gamepad Guide button, or start with `--leanback`. Back goes up one
level; at the top it asks before returning to the desktop view (the app never quits). The remote cheat-sheet,
gamepad map, key-remap file and Home Assistant notes are in `../mde-leanback/README.md`.
