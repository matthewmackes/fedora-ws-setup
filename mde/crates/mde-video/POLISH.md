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
