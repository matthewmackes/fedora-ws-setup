# EPIC: Bluetooth (B-series), one screen to add and look after speakers, headphones, remotes, game controllers and keyboards

Built 2026-12-06. Opens from Settings > Remotes > "Pair a remote, controller or keyboard" and Settings > Sound > "Bluetooth speakers and headphones".

| Piece | Where |
|---|---|
| Facts: `bluetoothctl` parsing, device kind (speaker / headphones / remote / game controller / keyboard / mouse / phone), agent events, plain-words failures, checked commands | `mde-leanback/src/host/bluetooth.rs` (14 tests, real output as fixtures) |
| The screen: Home (my devices) > Add a device (nearest first) > Pair > Trust > Connect > TV sound (speakers) > Ready; reconnect, disconnect, forget (asks first), Bluetooth on/off | `mde-leanback/src/host/btscreen.rs` (headless, 18 tests) |
| The running side: one `bluetoothctl --agent KeyboardDisplay` plus a 2 s refresher; ends when the screen is left | `mde-leanback/src/host/btsession.rs` |
| The picture, in the approved panel look | `mde-leanback-app/src/bt_view.rs` (preview test writes PNGs: see its module comment) |

Decisions:
- A game controller is a remote once paired: the input hub already reads gamepads from `/dev/input` (D-pad = arrows, A = OK, B = Back, Menu, X = Info, Y = Search). The "Ready" page says what each button does, and the viewer's first Down press on it proves it works.
- Only devices you can set up are listed (sound and control devices, nearest first); phones, computers and unnamed advertisers stay hidden until Yellow ("Other devices").
- A pairing request nobody asked for (a stranger's phone) is answered "no"; a PIN request from an old device is answered 0000.
- Every command line is a fixed word plus a checked MAC (`Cmd::line`); a device name never reaches the command stream.
- A speaker's sink is found by its address in `pactl list short sinks` and made the default; if it does not appear in ~8 s the page says the sound has not moved yet instead of failing.

Not done: renaming a device, per-controller button remapping (Settings > Remotes > Remap is still its own row), battery notifications outside this screen, LE-only remotes that need a bonding key the agent cannot give.
