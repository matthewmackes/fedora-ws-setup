# Cameras polish: 10 rounds of 10

Requested 2026-11-28: after the Cameras, scanner, Dashboard, chyron and viewer work, ten rounds of ten
polishing passes over the camera interface and everything around it. Each item is tested or
screenshot-checked. Epic W950–W959 in `../WORKLIST.md`.

## Round 1 — first run, loading and empty states (2026-11-29)

1. **Layer status line** under the weather: `radar just now · aircraft 7 · weather just now · border just now · alerts 4 · news 124`. A layer says what it is doing instead of staying silent (`cameras/status.rs`, 6 tests).
2. **Loading is said, not blank:** "Loading weather…" before the first reading; a layer that never loaded says "loading…".
3. **Failure is said:** after two failed rounds a layer reads "unavailable"; old data with failures reads "(stale, retrying)" instead of passing as fresh.
4. **Failed rounds are counted properly:** a worker that returns nothing counts as failed; a news round where every source was merely backing off is not a failure.
5. **Aircraft status distinguishes a quiet sky from no answer:** `aircraft::fetch` now returns `None` when neither feed answered and `Some(empty)` for a genuinely empty sky.
6. **Chyron loading text:** "Loading news and alerts…" until the first items arrive.
7. **Plainer note about keys:** "Add your 511NY key with the button below" (it said "in Settings", which did not exist as a place).
8. **Key button says what it will do:** "Add your 511NY key…" or, once saved, "Replace your 511NY key…".
9. **Border caption in plain words:** "no wait time reported" instead of "wait —".
10. **A one-line key hint on the desktop tab:** Arrows move · Enter opens · F1 weather · F2 scanner · F3 dashboard · F4 distance list · Esc closes.
