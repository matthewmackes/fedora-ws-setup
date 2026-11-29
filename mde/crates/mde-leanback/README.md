# mde-leanback

Shared core for the Lean Back (remote-first, 10-foot) UI of Neighbourhood Video and Music.
Epic **W830–W899** in `../WORKLIST.md` (decisions Q1–Q40, rules R1–R10).

Headless by design (rule R5): screens are pure-Rust models that turn an `Action` into `Effect`s.
The GTK view layer arrives with W833/W834; everything here is tested without a display.

| Module | Contract |
|---|---|
| `action` | The closed `Action` set, default evdev/gamepad maps, JSON remap file (R1) |
| `input` | `Dedupe` (one press, one action, R4) and `LongPress` (OK-hold = `OkLong`) |
| `focus` | Spatial D-pad `FocusGraph`, wrap rules, reachability check (R2) |
| `screen` | `Screen` trait, `Effect`, `Legend`, `Navigator` back-stack and exit prompt (Q13) |
| `osd`, `idle` | On-screen display model; idle fade, screensaver, "Still watching?" |
| `guide` | `GuideSource` (Timeline / Shelf), channel stepping, now/next, enrichment merge |
| `seek`, `digits`, `volume` | Accelerated seek, channel-number entry, system volume via `wpctl` |
| `testkit` | W845 harness: drive screens with `Action` scripts; reference `GridScreen` |

```bash
cargo test -p mde-leanback
```

## Using Lean Back

**Enter / leave.** `Ctrl+L`, the remote's Home key, or the gamepad Guide button toggles Lean Back; the
desktop entry also has a "Lean Back" action and `--leanback` starts in it. Back goes up one level;
at the top it asks "Press Back again to leave Lean Back", then returns to the desktop UI (the app
never quits).

### Remote cheat-sheet

| Key | In menus | In playback |
|---|---|---|
| Arrows | Move focus | Up/Down: previous/next channel, episode or bookmark. Left/Right: seek 10 s, then 30 s, 1 min, 5 min on rapid presses |
| OK | Select | Pause / resume. Hold: options (or press Menu / Info) |
| Back | Up one level | Stop, back to the list |
| Home | Jump to Lean Back Home | Same |
| Channel +/- | – | Next / previous channel, bookmark or track |
| Vol +/- / Mute | System volume, 5 % per press | Same |
| 0–9 | Jump to item N (0 = 10) | Live: type a channel number, OK or 1.5 s to tune |
| Red / Green / Yellow / Blue | See the legend bar (changes per screen) | Same |
| Info / Menu | – | Info bar / options panel (audio, subtitles, quality) |
| Guide | Open the channel guide | Mini guide strip |
| Page Up/Down | Page, or ±24 h in the guide | Same |

Every colour-key action can also be done with the D-pad and OK (rule R2).

### Gamepad

D-pad / hat = arrows · A = OK · B = Back · X = Info · Y = Search · LB / RB = channel down / up ·
LT / RT = seek back / forward · Start = Menu · Select = Guide · Guide button = toggle Lean Back.

### Remapping keys

A JSON file maps evdev key codes to action names; unknown names are an error, `"None"` disables a key:

```json
{ "402": "Next", "158": "None", "30": "Search" }
```

Action names: `Up Down Left Right Ok OkLong Back Home Menu Info Guide ChannelUp ChannelDown VolumeUp
VolumeDown Mute PlayPause Play Pause Stop SeekBack SeekForward Next Previous Digit0…Digit9 Red Green
Yellow Blue Search Subtitles Audio PageUp PageDown ToggleLeanBack`.

### Phone, KDE Connect and Home Assistant

There is no separate remote app. Media keys and KDE Connect work through MPRIS; Home Assistant can use
the Video control API (`127.0.0.1:3848`; set `NV_CONTROL_BIND=0.0.0.0` and `NV_CONTROL_TOKEN` to reach
it from another machine):

```yaml
rest_command:
  video_toggle:
    url: "http://tv.local:3848/toggle"
    method: POST
    headers: { Authorization: "Bearer YOUR_TOKEN" }
  video_next:
    url: "http://tv.local:3848/next"
    method: POST
    headers: { Authorization: "Bearer YOUR_TOKEN" }
  video_seek_30:
    url: "http://tv.local:3848/seek/30"
    method: POST
    headers: { Authorization: "Bearer YOUR_TOKEN" }
```

### Windows Media Center remote (Vista era, Microsoft / Zotac)

Both the Linux MCE key codes (rc-core receivers) and the HID keyboard mode of the receiver are understood:

| Button | Does |
|---|---|
| Arrows, OK, Back (or Clear) | Move, select, go back |
| Green Windows button, My Videos | Lean Back Home |
| Guide, Live TV | Programme guide |
| More / Details | Info (options) |
| Ch +/-, Vol +/-, Mute | Channel up/down, system volume, mute |
| Play, Pause, Stop, Rewind, Fast forward, Skip back/forward | Playback |
| Record | Red key (Record in the guide) |
| DVD menu, Recorded TV | Menu |
| 0 to 9 | Channel number entry |

In HID keyboard mode many buttons arrive as Ctrl (+Shift) + a letter (Guide = Ctrl+G, Details = Ctrl+D, Record = Ctrl+R,
Live TV = Ctrl+Shift+T, Play = Ctrl+Shift+P, Pause = Ctrl+P, Stop = Ctrl+Shift+S, Fast forward = Ctrl+Shift+F, Rewind =
Ctrl+Shift+B) and the volume keys are F8 to F10; the Video app tracks Ctrl and Shift on the remote's own device.
Receivers that call themselves "...IR Receiver... Keyboard" are recognised as remotes. Devices are rescanned every
few seconds, so a remote plugged in later works without restarting. Anything can be changed in `keymap.json`.

**Checked on real hardware (2026-11-28, a Microsoft Media Center remote with a Philips MCE USB receiver in keyboard mode):**
Up, Down, Left, Right (103, 108, 105, 106), OK (28), Back (158 and Esc 1), Play 207, Pause 119, Stop 166, Rewind 168, Fast forward 208,
Skip back 165, Skip forward 163, Record 167 (red key), Vol + / - (115 / 114), Ch + / - (402 / 403), digits 1 to 9 (codes 2 to 10),
Guide 362 (`KEY_PROGRAM`) and More / Details 130 (`KEY_PROPS`). Mute, 0, the green Windows button, Live TV and DVD menu
have not been pressed yet. `neighbourhood-video --remote-test` shows what any button sends.
