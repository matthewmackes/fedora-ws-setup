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

## Network bar and buffering screen

**Network bar** (top of the player, for Jellyfin, YouTube and Pluto; Settings → Live → "Network bar in the player"):
the source, the buffer, stalls, the stream's download rate, the Wi-Fi network with band, signal, link rate and
retries (or the wired link speed), and the round-trip time and loss to the server. It turns amber when the signal
or latency is weak and red when the picture freezes. Hover it for the full text; press `I` for more.

**Buffering screen:** whenever playback waits on the network the picture is covered by a black screen with loading
bars. It names the step (Reaching Source, Capturing Buffer, Starting Playback, Reconnecting), says why when it can
("Weak Wi-Fi signal (-72 dBm)…") and counts down 12 seconds. At zero it goes back to the previous channel (or leaves
the player) with a notice.

| Key / remote | Does |
|---|---|
| Esc, Backspace, Back | Cancel and go back now |
| Enter, OK | Retry now with a fresh connection |
| Page Up / Down, Ch +/- | Switch away to the neighbouring channel or episode |
| `I`, Info | Show technical details |

The sound fades with the picture. With "Reduce motion" on (or the desktop's animations off) the bars stand still and
the screen cuts instead of fading. `neighbourhood-video --demo-buffering` plays through every step without a server.

**Live recording buffer** (Settings → Live): Pluto channels are recorded a little ahead and played 10, 20 or 25
seconds behind live, so short network drops do not freeze the picture. Off plays the channel directly. A log of
stalls is kept in `~/.cache/neighbourhood-video/pluto/health.log`.

## WNY Now (the Cameras screen)

The Cameras screen is **WNY Now**, a radar-console map of Western New York in the desktop's Home tabs and in Lean Back
(Menu → Cameras). It is live: NOAA radar loop, aircraft (adsb.fi / adsb.lol), Buffalo's conditions and the lake, airport,
river and earthquake readings, CBP border waits, NWS / Great Lakes marine / IPAWS alerts, and news headlines in the
ticker. Nothing is fetched until the tab is shown, and every layer pauses while it is off screen.

| Key / remote | Does |
|---|---|
| Arrows, OK, Back | Move between pins, open one (a crossing opens its card, a camera its picture), step out |
| Mouse | Hover focuses a pin, click opens it, the wheel zooms |
| `+` / `-` / `Z`, FF / RW | Zoom 5, 10, 25 or 50 miles (remembered); never closer than keeps Home in view |
| `M`, Menu | The bottom sheet: Menu, Conditions, Scanner, Aircraft, Bridges, Distance, Settings |
| F1 / F2 / F4, Red / Green / Blue | Sheet tabs. F3 / Yellow is the fullscreen console (any key but Space and Right leaves) |
| Space, Play/Pause | The tour on or off. The tour visits the weather, notable aircraft, bridges, headlines, cameras and alerts by itself |
| `I` | Open the headline in the ticker |

Settings (in the sheet): the 511NY key, Home (an address, sent once to the US Census geocoder), the tour, the alert
chime and the ticker. Severe and Extreme alerts take over the top of the screen once, with a quiet chime. Arrival and
departure lines for Buffalo and Niagara Falls are **inferred** from tracks and are labelled as such.

No traffic or scenic camera pictures are connected yet: 511NY needs a developer key and the keyless sources probed so
far (W994 in `../WORKLIST.md`) have no usable image address. The camera view itself is built. With a 511NY key saved (Settings → 511NY key) the app lists 511NY's cameras within 50 miles.
You can also add your own public camera pictures, no key needed, in `~/.config/neighbourhood-video/cameras.json`:
`"custom_cameras": [{"name": "Canalside", "url": "https://example.org/cam.jpg", "lat": 42.878, "lon": -78.876, "every_secs": 30}]`
(the address must be a picture that refreshes, http or https; one that is outside the 50-mile area or has no name is skipped and the reason is printed when the tab starts).

Demos (no network): `neighbourhood-video --demo-wnynow --scenario calm|storm|lake-effect|emergency|stale|night
--state <screen> --freeze --perf --zoom MILES --exit-after SECONDS`, `--script 1000:menu,2500:camera:peace` for keys, and
`--demo-cameras --tab` for the live tab in its own window. Credits for every data source and licence are in the sheet's
Settings tab, not on the map. The spec and every item's status are in `EPIC-WNY-NOW.md` and `../WORKLIST.md` (W960-W999).

## Testing a remote

`neighbourhood-video --remote-test [seconds]` lists the remote-like devices, then prints each press as the key code
and the Lean Back action it becomes ("press code 103 -> Up"). `--selftest` also reports whether a remote is attached.
Keys it shows as "unmapped" can be given an action in `~/.config/mde-leanback/keymap.json` (the one remap file for Video and Music; the older `neighbourhood-leanback/keymap.json` and `neighbourhood-video/leanback-keys.json` are merged into it automatically the first time an app starts).

**Remote tested (2026-11-29, `--remote-test`, one remote at `/dev/input/event13`):** Up/Down/Left/Right (103/108/105/106), OK (28, acts on release), Back (158), Info (130), Guide (362), Play/Pause/Stop (207/119/166), Rewind/Fast-forward (168/208), Previous/Next (165/163), Red (167), Volume Up/Down/Mute (115/114/113), Channel Up/Down (402/403) and the digits 1-9 and 0 all map. `*` and `#` arrive as Shift+8 and Shift+3, so they act as Digit8 and Digit3. Codes 142 and 143 (sleep and wake) are unmapped. Home, Menu, Green, Yellow and Blue never reached the tester, so this remote seems not to have them (the keyboard still reaches the sheet tabs with F1, F2 and F4 and the console with F3).
