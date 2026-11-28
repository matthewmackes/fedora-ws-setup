# Video suite polish log

Goal (2026-11-28): 10 rounds of 10 polish passes over `mde-video` and `mde-leanback`. Each pass has one focus,
one measurable check, and is only logged when the code was actually changed and the tests ran.

| Round.Pass | Focus | Result |
|---|---|---|
| 1.1 | Compiler warnings in mde-video | 9 warnings in the bin and lib down to 3 (dead code removed: `respond`, `glib_flags`, `FLAGS`, `lb_player_page`, `Lb::mode`, `BufView::step`, an unused import and variable). 361 tests pass. Left: three never-read fields (`store`, `ended`, `volume`) |
| 1.2 | Panic safety of the new background state | Mutex locks in `timeshift`, `plutocache` and `netinfo` no longer panic on a poisoned lock (a crashed recorder thread could otherwise take the UI thread down with it). Tests pass |
| 1.3 | Buffering cover cannot get stuck | The cover is cleared when a cast takes over or nothing is loaded, reset for each new playback, and kept (with its 12 s countdown) across reconnects, OK-retry and channel switches |
