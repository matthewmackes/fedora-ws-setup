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

## Round 2 — map readability (2026-11-29)

1. **Aircraft labels no longer collide:** a label that would land on another is left out (the plane icon stays) — `cameras/labels.rs::place`, 7 tests.
2. **Labels flip at the edge** instead of being cut off by the map border.
3. **Emergencies win:** an emergency plane's label is placed first and the plane is drawn last, so it is never hidden or covered.
4. **Labels keep clear of pins:** camera, border and feed pins reserve space, so a plane label never sits on a pin.
5. **Ring distances readable:** "10 mi / 25 mi / 50 mi" are outlined and brighter over water and radar.
6. **Radar slightly see-through (85 %)** so shorelines and rings stay visible under the echoes.
7. **Scanner-feed pins smaller and a little dim,** so cameras and border crossings stay the stars where feeds crowd downtown.
8. **The focused pin shows its name on the map** (camera name, "N cameras" for a cluster, border crossing with its wait, feed name), placed clear of the edge.
9. **A one-line symbol legend** (camera kinds, border diamond, police/fire/both triangles, aircraft) in the colours the map uses.
10. **A shorter icon credit** ("Icons: Font-GIS (J.-M. Viglino), Font Awesome Free · CC BY 4.0") that no longer runs under the map title; attribution kept.
