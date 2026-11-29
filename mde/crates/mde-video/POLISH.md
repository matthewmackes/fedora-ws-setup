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
