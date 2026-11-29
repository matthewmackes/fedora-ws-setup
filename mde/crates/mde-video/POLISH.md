# Video suite polish log

Goal (2026-11-28): 10 rounds of 10 polish passes over `mde-video` and `mde-leanback`. Each pass has one focus,
one measurable check, and is only logged when the code was actually changed and the tests ran.

| Round.Pass | Focus | Result |
|---|---|---|
| 1.1 | Compiler warnings in mde-video | 9 warnings in the bin and lib down to 3 (dead code removed: `respond`, `glib_flags`, `FLAGS`, `lb_player_page`, `Lb::mode`, `BufView::step`, an unused import and variable). 361 tests pass. Left: three never-read fields (`store`, `ended`, `volume`) |
| 1.2 | Panic safety of the new background state | Mutex locks in `timeshift`, `plutocache` and `netinfo` no longer panic on a poisoned lock (a crashed recorder thread could otherwise take the UI thread down with it). Tests pass |
| 1.3 | Buffering cover cannot get stuck | The cover is cleared when a cast takes over or nothing is loaded, reset for each new playback, and kept (with its 12 s countdown) across reconnects, OK-retry and channel switches |
| 1.4 | Idle cost of the network probe | `Monitor::clear_target` on leaving the player: no TCP probes or `iw` calls while nothing plays; a probe that finishes after the target is cleared is dropped. Test added |
| 1.5 | False alarms on on-demand video | Buffer cut-offs for Jellyfin/YouTube files are lower than for live (a healthy decoder queue of 0.9 s no longer turns the bar amber). Test added |
| 1.6 | Cover flashing on pause/resume and seek | Resuming or seeking gives the picture 0.8 s to move before the buffering cover may appear, so pressing play does not cost a one-second black flash |
| 1.7 | Regression sweep | Tests for the Neighbourhood crates: media-core 47, leanback 178 (194 `#[test]`s; 15 only compile with the GTK feature, which Video/Music turn on: 193 when run together), video 364, music 135, network-neighbourhood 66. All pass. (`cargo test --workspace` fails in an unrelated vendored smithay example) |
| 1.8 | Say why it is waiting | The buffering screen explains likely network causes in plain words: weak Wi-Fi signal with the dBm value, heavy Wi-Fi retries, a source that does not answer, packet loss. `Snapshot::hint` is tested |
| 1.9 | Warnings in mde-leanback | Already zero; checked, only two invariant `expect`s in the navigator remain (a stack that always has a root) |
| 1.10 | Dead fields | `store`, `ended` and `volume` removed: mde-video now builds with no warnings of its own |

Round 1 (10 passes) complete: warnings, panic safety, cover edge cases, probe cost, thresholds, resume grace, regression sweep, network hints, dead fields.

## Round 2: hostile and odd input

New `tests/robustness.rs` (deterministic pseudo-random input, 3000 cases each) and one server test.

| Pass | Focus | Result |
|---|---|---|
| 2.1 | HLS parsers (`parse_master`, `parse_media`, `parse_attrs`, `resolve`) | No panic on garbage |
| 2.2 | Network parsers (`iw`, station dump, route table, URLs) | No panic on garbage |
| 2.3 | **Bug found:** IPv6 hosts | `host_port` kept the brackets (`[::1]`), the resolver rejected it, and the buffering screen would have blamed "the source is not answering". Brackets are stripped and an IPv6-only host is now probed for round-trip time |
| 2.4 | Pluto JSON parsers | No panic on garbled JSON |
| 2.5 | Buffering screen state machine | 20 000 random events: opacity and sound gain stay in 0..1 and add to 1, the countdown never exceeds 12 s |
| 2.6 | Health model | Survives NaN, infinity, negative and time-reversed readings |
| 2.7 | Disk cache | Eight threads writing and reading at once: the file is always whole |
| 2.8 | Recorder's local server | Junk, truncated, oversized and path-traversal requests are ignored; it keeps serving |
| 2.9 | Lean Back screens under random keys | Home (with and without external sources), an empty Browse grid and Search take 4000 random actions each with random timing: no panic |
| 2.10 | Navigator under random keys | 5000 random actions: the root is never popped, and afterwards Back always reaches "leave Lean Back" (R3: no trap) |

Round 2 (10 passes) complete. One real bug found (IPv6 hosts), fixed.

## Round 3: efficiency

| Pass | Focus | Result |
|---|---|---|
| 3.1 | Pipeline measurement | `live_stats()` walks the whole pipeline; it now runs at most twice a second instead of every 150 ms tick |
| 3.2 | Top bar widget | The label text and colour class are set only when they change (each `set_text` re-measures the label) |
| 3.3 | Buffering cover widgets | Per-frame updates touch opacity, visibility and labels only when their value changed |
| 3.4 | Host string and hint churn | The probe host is compared before it is rewritten |
| 3.5 | `iw` process launches | Wi-Fi details (two `iw` runs) are read every other round; the other round reuses the last reading |
| 3.6 | Recorder server | Segments are served from the shared buffer instead of being copied per request |
| 3.7 | Bar animation | The loading bars redraw at 30 fps instead of 60 (they move slowly). Measured on the demo screen, software-rendered: about 7 % of one core while animating |
| 3.8 | Health log | Checked: it writes one line per 30 s and trims only past 200 KB; no change needed |
| 3.9 | Audio fade | Checked: the volume is touched only while a fade is under way; no change needed |
| 3.10 | Recorder memory | Checked: each track is capped at half of 160 MB and evicts behind the served window; no change needed |

Round 3 (10 passes) complete.

## Round 4: accessibility, settings and docs

| Pass | Focus | Result |
|---|---|---|
| 4.1 | Screen readers | The buffering cover announces "Buffering. <step>" |
| 4.2 | Reduce motion, model | With reduced motion the cover and the sound cut instead of fading; the 600 ms minimum hold stays so it never flashes. Test added |
| 4.3 | Reduce motion, view | Bars stand still under the app setting or the desktop's animations switch |
| 4.4 | Narrow windows | The top bar's tooltip carries the full text (one fact per line) |
| 4.5 | Hide the bar | New setting "Network bar in the player"; the title bar closes the gap when it is off |
| 4.6 | Settings migration | An old settings file gets the 20 s buffer and the bar on; new fields round-trip. Test added |
| 4.7 | Hand-edited settings | The recording buffer is clamped to 25 s (more than Pluto keeps is meaningless) |
| 4.8 | Docs | README section: bar, buffering screen, keys, recording buffer, health log |
| 4.9 | Demo | `--demo-buffering` shows the Wi-Fi hint |
| 4.10 | Demo | `NV_DEMO_REDUCE=1` shows the reduced-motion look |

Round 4 (10 passes) complete.

## Round 5: finish the wiring Lean Back was missing

| Pass | Focus | Result |
|---|---|---|
| 5.1 | W844 "Still watching?" | New `lb/still.rs` (6 tests): after 3 h with no key during playback it asks, counts 60 s, then pauses a video or stops a live channel; a key or a pause withdraws it. Wired into Video's Lean Back with the toolkit's prompt |
| 5.2 | W843 screensaver | After 10 min in menus (never over a playing video) a black screen with the clock appears; the first key only wakes it and does not also act. Fanart is not fed yet |
| 5.3 | Leaving Lean Back | The prompt and screensaver are cleared when the mode switches to the desktop UI |

Round 5 is in progress (3 of 10).
| 5.4 | W836 key hints | New `lb/hints.rs` (2 tests): the first three playbacks in Lean Back show a toast with the keys ("Ch + / Ch -: change channel · OK: pause · Info: options", or Left/Right for on-demand), then it stops. The count is saved in settings |
| 5.5 | W848 tile art | Tile posters are decoded and shrunk to twice the tile size on a worker thread (never enlarged) instead of decoding full-size files on the UI thread. Test: 800x600 to 200x150, a small image stays small, junk and missing files are ignored |
| 5.6 | Backdrop lag | The Home backdrop is decoded at screen size off the UI thread, and a result that arrives after focus moved on is dropped (a fast D-pad move cannot put an old backdrop on top of a new one) |
| 5.7 | W850/W857 the programme guide | The Lean Back "Live TV" route now opens the real Timeline guide (sticky channel column, 30-minute columns, badges, focus ring, colour keys) over the Pluto channels and the guide already loaded for the Live tab, with no network on the UI thread; the plain channel grid stays as the fallback when nothing is loaded |
| 5.8 | **Bug found by looking at it:** guide time header | The time labels showed only "…" because a label placed in a `Fixed` has no width. Each header label now gets one column of width (fixed in `mde-leanback`) |
| 5.9 | Look at it without a server | `neighbourhood-video --demo-guide` shows the guide over made-up channels |
| 5.10 | Guide to tune path | Test: OK on the airing programme tunes the channel number, and Down then OK tunes the next channel |

Round 5 (10 passes) complete.

## Round 6: YouTube shelf and dead ends

| Pass | Focus | Result |
|---|---|---|
| 6.1 | W858 YouTube shelf | The YouTube route opens the Shelf guide (a row per subscribed channel, newest videos beside it, watched marks) when there are subscriptions and videos; the plain grid stays as the fallback |
| 6.2 | Look at it | `--demo-guide --shelf` shows the shelf over made-up channels (screenshot checked) |
| 6.3 | Play from the shelf | The shelf's play effect (channel id + video id) starts that video |
| 6.4 | Watched marks | Yellow on a shelf video marks it watched in the local list (`Account::set_watched`, tested; nothing is sent to YouTube) and updates the shelf at once |
| 6.5 | Dead ends | Movies, Shows, Live TV, YouTube and Bookmarks no longer open an empty screen: a toast says why and what to do next |
| 6.6 | Wording | `empty_message` is one tested function, one short sentence with the next step per route |

| 6.7 | Guide beyond 4 h | Opening the guide fetches the next 8 hours once (off the UI thread, "Loading the guide…") and merges them without duplicates (`merge_guides`, tested), so the guide is no longer empty past the first 4 h; it is not refetched on every open |
| 6.8 | Guide clock | The open guide's clock ticks every second (the "now" line, "starting soon" tints, due reminders) instead of staying at the moment it was opened |
| 6.9 | Reminder prompt | A due reminder says on screen "Starting now on <channel>: <title>. OK to watch, Back to dismiss" (the model had the prompt but nothing drew it) |
| 6.10 | Reminders survive restart | Reminders are saved to `~/.local/share/neighbourhood-video/reminders.json` when they change and loaded when the guide opens; a missing or corrupt file is an empty list. Tested |

Round 6 (10 passes) complete.

## Round 7: shared code and the Music leftovers

| Pass | Focus | Result |
|---|---|---|
| 7.1 | W880 shared launcher | `leanback::launch` (App, effect keys, `launch`, 2 tests) replaces the private copies in Video and Music; Video refuses to launch itself; the frozen `Effect` enum is untouched (the `launch:<app>` string convention is the contract) |
| 7.2 | Remote maps agree | New test compares the desktop remote map (`ir::map_key`) with the Lean Back map for every key code. **Found:** KEY_EPG (365) was "Menu" on the desktop (cycling subtitles) but "Guide" in Lean Back; the desktop no longer takes it |
| 7.3 | **Real hardware: MCE IR receiver** | The user's Philips MCE USB IR receiver registers as a HID device named "...IR Receiver- Spinel plus Keyboard", and `looks_like_remote` rejected every name containing "keyboard", so Video would not have read its raw events. Names that say IR receiver / MCE / eHome / infrared now count as remotes first. Test added. Key presses from the real remote not yet captured |
| 7.4 | Remote hot-plug | Remotes and gamepads are rescanned every 3 s; one plugged in later, or unplugged and plugged back in, is opened without restarting the app (before, the list was read once at start and a replug was dead). The key-event channel is now always drained. Test: only new devices are opened |
| 7.5 | Windows Media Center remote, Linux key codes | Green Windows button, My Videos (Home), Live TV (Guide), Record (Red), DVD menu and Recorded TV (Menu) added to the toolkit map; table test for 31 buttons |
| 7.6 | Windows Media Center remote, HID keyboard mode | Ctrl / Shift are tracked on the remote's own device so Guide, Details, Record, Live TV, Play, Pause, Stop, Fast forward, Rewind, Skip and the F8-F10 volume keys work; the Windows key is Home; modifiers never stick. Test. The README has the button table |
| 7.7 | Real receiver check | Ignored test `a_real_remote_receiver_is_found_and_opened`: on this machine the MCE receiver (`/dev/input/event13`) is found and opened by `start_raw` |
| 7.8 | `--remote-test` | `neighbourhood-video --remote-test [seconds]` prints the devices and each press as key code and Lean Back action, through the same remap file the app reads. Checked running against the real receiver (no presses arrived in the 5 s test) |
| 7.9 | `--selftest` | Reports whether a remote or gamepad is attached |
| 7.10 | Docs | README: how to test a remote and map unmapped keys |

Round 7 (10 passes) complete.

## Round 8: races, real hardware

| Pass | Focus | Result |
|---|---|---|
| 8.1 | Music genre art (W870 leftover) | Genre tiles show the server's picture when the genre has a Primary image tag, never a broken image otherwise. Test |
| 8.2 | Reconnect race | A delayed Pluto reconnect no longer starts a channel after the viewer left the player or changed channel during the wait |
| 8.3 | Stale tune answers | Every tune bumps a counter; a slow session or recording-buffer start for an earlier channel is dropped instead of overriding the newer tune |
| 8.4 | Recording cushion | Test: unknown until the player asks for its first segment, then counts everything recorded ahead of the playhead, never negative |
| 8.5 | Saved cache in Settings | Settings → Live shows what channel list and guide are saved (age and size) and has a Clear button. Test for the summary text |
| 8.6 | **Real remote captured** | Tested on the user's Microsoft Media Center remote through `--remote-test`: Up, Down, Left, Right, Back, Esc (Back/Clear), Play, Pause, Stop, Rewind, Fast forward, Skip back, Skip forward, Record (Red), Vol +/-, Ch +/-, digits 1 to 9 all map correctly. Two codes were unmapped and are now fixed: 362 (KEY_PROGRAM, the Guide button) and 130 (KEY_PROPS, More / Details). Not yet pressed: Mute, 0, the green Windows button, Live TV, DVD menu |
| 8.7 | `--remote-test` output | OK shows as "Ok (acts when released)" instead of looking unmapped; modifiers and truly unmapped codes are labelled apart |

| 8.8 | Health log | The 30-second "ok" line also carries the recording buffer's numbers (seconds kept, upstream ok/failed, gaps), so a bad session can be read afterwards |
| 8.9 | README | The hardware-checked remote codes are listed with what is still unpressed |
| 8.10 | Captured codes end to end | Test pushes the codes captured from the real remote through the whole input hub (map, de-duplication, OK on release) |

Round 8 (10 passes) complete.

## Round 9: measure and keep alive

| Pass | Focus | Result |
|---|---|---|
| 9.1 | Any key counts as "I am here" | A remote button the app has no action for (for example one the remote sends that is unmapped) now still resets the 3-hour "Still watching?" and wakes the screensaver; before, only mapped keys did |
| 9.2 | **W886 guide scroll benchmark, measured on the T480** | `neighbourhood-video --demo-guide --bench`: 596 frames, median 16.7 ms, p99 16.7 ms, max 33.3 ms, 109 MB, 8 rows and 19 cells alive for 24 channels. R9 budget met; the command exits non-zero when it is missed |

 
| 9.3 | **Idle CPU and memory on Home (R9), measured** | With a server connected, the Home page used 30 to 44 % of a core and grew from 520 to 680 MB in 30 s while nothing was happening: the hero's slow zoom was a continuous CSS animation that made GTK re-render the whole page 60 times a second. The zoom is now stepped (40 steps over 20 s, about two renders a second, visually the same). Same click-through test after the change: 0 to 10 % (mostly 0 to 5 %) and a steady 170 MB |
| 9.4 | Measuring tool | `--demo-zoom [steps]` shows the zoom alone for measuring; the click-through test used python-xlib's XTEST to press the server row so the measurement needs no one at the keyboard |

Round 9 is in progress (4 of 10).
