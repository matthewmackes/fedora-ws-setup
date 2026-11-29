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

## Round 3 — remote and keyboard flow (2026-11-29)

1. **A Menu key (M) opens a list of everything the colour keys do** — Weather, Scanner, Dashboard, Distance list — so every colour-key action is reachable without colour keys (rule R2). Test: each entry reachable from the menu.
2. **The Menu shows each action's shortcut** (F1–F4) so people learn the fast route.
3. **Number keys jump to the Nth nearest camera** (1 = nearest, 0 = the tenth); out-of-range numbers do nothing.
4. **Number keys pick the Nth feed in the Scanner panel.**
5. **The distance list now has an on-screen view:** cameras grouped by 0–10 / 10–25 / 25–50 miles with counts and names, and an honest "No cameras yet" when there are none (it was a model flag with no picture before).
6. **The hint line follows what is open** (map, camera picture, scanner panel, menu or distance list, dashboard), so the keys shown are the keys that work.
7. **The Dashboard says "press any key to leave."**
8. **Focus returns to the map after the 511NY key dialog** closes, so the keyboard keeps working.
9. **Back closes the Menu and the distance list before anything else** (tested: the first Back never reaches the "leave" prompt).
10. **Page Up/Down steps to another camera while a picture is open** (the model's Channel Up/Down), and the hint line says so.

## Round 4 — the camera viewer (2026-11-29)

1. **Kind and colour:** the headline carries the camera's type in its map colour (`● I-190 at Church St · Traffic · 511NY · 0.4 mi`).
2. **The refresh interval is shown** ("refreshes every 3 s").
3. **Picture age, and an amber "Old picture" warning** once it is older than three refreshes.
4. **A "Nearby:" weather line** (nearest station's current conditions).
5. **A scanner hint** ("12 scanner feeds cover this area (F2)") counting each feed once.
6. **Names are escaped for markup** (a camera called "Church St & Elm" shows correctly).
7. **The picture size follows the window** (about 38 % of the map width, 300 to 520 px, 16:9).
8. **The last good picture stays on screen** with a warning under it when the camera stops answering (it no longer blanks).
9. **Network errors read plainly** — "could not reach the camera" — instead of a URL and a socket error.
10. **Age wording never contradicts itself** ("40 s old", "2 min old", never "old (just now)"); found by stopping the test server and looking.

Tests: `cameras/viewer_text.rs` (6) and `still.rs`; checked on screen with a local test server, including the stale state.

## Round 5 — the scanner panel and audio behaviour (2026-11-29)

1. **A title with the place:** "SCANNER · near Peace Bridge" (a camera's name, "N cameras", a crossing or a feed).
2. **Rows numbered for the number keys** (1–9, then 0), matching what the keys do.
3. **Each row tagged in its map colour** (▲ blue police, red fire, purple both) so the panel and the map agree.
4. **The feed being listened to is marked** (♪) and survives camera changes.
5. **A window of at most ten rows** around the cursor with "↑ N more" / "↓ N more" instead of a list that grows off the screen.
6. **A note that some feeds run behind real time** (Broadcastify premium is live), shown only when there is something to listen to.
7. **Plain guidance when nothing covers a place:** "No police feed covers this area. Try a pin nearby."
8. **Feedback when a feed is opened:** "Opening Broadcastify's player in your browser…", or a plain failure line; only Broadcastify listen-page addresses are ever opened.
9. **The hint line for the panel** says what works (Up/Down, 1-9, Enter opens Broadcastify, Esc closes).
10. **The panel text is a pure, tested function** (`scanner::panel_markup`, escaped for markup, 3 new tests) instead of view code.

Checked on screen with the real 26-feed catalogue.

## Round 6 — weather, aircraft and layer presentation (2026-11-29)

1. **A Conditions panel on the Red key** shows the extra layers that had only existed as code: Lake Erie level, water temperature and wind; airport weather; river gauges; earthquakes; sun and moon.
2. **Airport flight categories are coloured** (VFR green, MVFR blue, IFR red, LIFR purple).
3. **Sunrise, sunset and the moon phase are computed offline,** with the US daylight-time rule (second Sunday of March to first of November) tested at the boundaries.
4. **Aircraft are coloured by altitude** (warm low to cool high; emergencies stay red), with a legend ramp under the map.
5. **The weather text carries the observation's age** ("KBUF 45°F, wind 13 mph, Cloudy · 42 min ago").
6. **The panel says how old its readings are** and refreshes every ten minutes.
7. **"conditions" joins the layer status line** (loading, just now, unavailable, stale).
8. **Red or Esc closes the panel,** and the hint line says so.
9. **A red banner on the Cameras map for new severe and extreme alerts** (NWS, Great Lakes marine and IPAWS including Amber Alerts), for 30 seconds, then the chyron tag carries on (Q6).
10. **One alert never banners twice, and the worst new alert wins** when several arrive together (`BannerWatch`, 3 tests); the Dashboard keeps its own banner.

Checked on screen: the panel with real readings, the banner through the real watch path.

## Round 7 (Dashboard)

Done: clock and date in the caption (updated each second), night dimming 22:00–06:00 (`night_opacity`, tested), hidden pointer while the Dashboard is active (restored on leave). Map: full window, first-ring zoom by default, +/-/Z zoom, four road lines, city icon, Home pin type.
Also done: legend and hints hidden in the Dashboard, screen-idle inhibit held while it runs. Chyron separators (a dim diamond in each gap) done; Dashboard screenshot-checked. Round 7 complete.

## Round 8 (map workflow) — in progress

Done so far: `H` jumps focus to the Home pin (tested); road names no longer sit under the status text at the top; the hint line lists +/- zoom and H.
Also done: the zoom is remembered between runs (config, never closer than keeps Home in view). Not done by design: Channel Up/Down as zoom (they already step cameras by distance). Also done: the Menu list has "Go to Home" and "Zoom (next view)" for a remote with no keyboard (tested through the menu test). Open: scanner-panel flow checks.

## Round 9 (map legibility) — in progress

Done so far: the Home label flips to the left of its pin when it would run off the window's right edge (build checked; not screenshot-checked).
Also done: road names are placed with the label placer (clear of pins, other labels and the status text; builds and tests pass, not screenshot-checked). Ring labels now sit on the ring's upper-right and are skipped when off the window. Empty-state notice shortened to fit one line. Round 9 complete (screenshot check pending a clear display).

## Round 10 (final pass)

Ran: `cargo test` for mde-video, mde-leanback and mde-music (559, 206, 136 and smaller suites, all pass; the whole-workspace run fails only in an example of the vendored `smithay-drm-extras`, unrelated to this work). Fixed the one lint in the Cameras UI (a `drop` of references). No new features.
Not verified on screen: the round 8–9 map changes (Home flip, road-name placement, ring labels, zoom memory, Menu Home/Zoom); the scanner-panel flow check needs a clear display.

## Overlay review (user goal: map overlays were ungrouped, repetitive or not useful)

Screenshot-checked 2026-11-29.
- Status line: was six "… just now" entries; now one dim line that names only layers that are loading, unavailable or stale, or "all layers live" (`LayerStatus::attention`, tested).
- Legend: grouped into three (camera colours, crossings/feeds, aircraft); camera colours are left out when there are no cameras (`legend_markup`, tested).
- Border crossings: no "–" label when no wait is reported; the focused crossing's wait is shown once (in the focus label) instead of on the pin, the focus label and the caption.
- Title: "25 MI VIEW" (was "WESTERN NEW YORK · 25 MI VIEW", which repeated the rings).
- Credit shortened so it is not cut off; hints reduced to the keys that matter, with "M menu for more" (the menu reaches the rest).
- Bug: the radar image spilled over the legend, chyron and hint bars; the map area now clips it.
Left as is: ring labels, compass, city icon, Home pin (each carries information nothing else does).
- Removed on request: the "Live now: …" explainer under the map and the layer status line at the top left (the model still tracks layer health).

## Bottom third refactor (user request)

Under the map, top to bottom: **information band** (current temperature large with conditions, wind and station/age on the left; the alert state on the right: green "No active alerts", or a coloured "▲ N alerts · worst alert" line, or "Checking alerts…" until the first round arrives), then the **map key**, then the **chyron**, then the focus caption, hints and key button. The corner weather overlay is gone (the map is clear of it). Pure formatting is in `cameras/infoband.rs` (5 tests). Screenshot-checked.
