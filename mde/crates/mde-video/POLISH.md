# Video suite polish log

Goal (2026-11-28): 10 rounds of 10 polish passes over `mde-video` and `mde-leanback`. Each pass has one focus,
one measurable check, and is only logged when the code was actually changed and the tests ran.

| Round.Pass | Focus | Result |
|---|---|---|
| 1.1 | Compiler warnings in mde-video | 9 warnings in the bin and lib down to 3 (dead code removed: `respond`, `glib_flags`, `FLAGS`, `lb_player_page`, `Lb::mode`, `BufView::step`, an unused import and variable). 361 tests pass. Left: three never-read fields (`store`, `ended`, `volume`) |
