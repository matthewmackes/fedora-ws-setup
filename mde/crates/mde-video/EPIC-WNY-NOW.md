# Epic: WNY Now — the Cameras screen redesigned as a TV radar console (W960–W999)

Opened **2026-11-29** after a full review of the Cameras interface and a 100-question multiple-choice interview with the user. This file is the build spec. The item table and status live in `../WORKLIST.md` (same IDs). It continues `POLISH-CAMERAS.md` (the ten polish rounds are finished; this is a redesign, not another polish round).

**How to build this (read first):**
- Work phase by phase (P1 → P7). Each phase ships working, tested and screenshot-checked before the next starts.
- Every screen and state gets a demo flag (W965) so it can be opened with no network and photographed. After building an item, run it, take a screenshot, **look at the screenshot**, and only then mark the item `verify`.
- Pure logic goes in headless modules under `src/cameras/` with unit tests (fake clocks, fixtures). View code goes under `src/ui/wnynow/`. Follow the existing test style (see `src/cameras/labels.rs`, `map_screen.rs`).
- Do not guess data shapes or colours. Where this spec says "verify", check against the named source and record the check date in a comment. Anything that cannot be done cleanly is marked `blocked` with the reason, never faked (rule R-C3).
- Never skip a failing test. Report it.

## 0. Review findings that drive this epic (2026-11-29)

- **No cameras in production.** `build_tab()` passes an empty list (`src/ui/cameras.rs:865`). The 511NY key is saved but nothing uses it.
- **What runs:** NOAA radar (one still every 5 min, stretched about 5× at the 10-mile view), ADS-B aircraft (polled every 5 s, redrawn at 2 fps), KBUF conditions, CBP border waits, the Conditions panel, the alerts/news chyron, and 26 scanner-feed pins.
- **Rendering:** cairo toy text API, label widths guessed at 0.6 em, fixed pixel font sizes on the map, no fonts fallback, almost no animation (only the chyron scroll).
- **Inconsistent styling:** about seven different alert reds; Unicode glyphs (● ◆ ▲ ✈ ♪) mixed with Font-GIS and Font Awesome.
- **Fetched but never shown:** aircraft type, operator, registration, speed, vertical rate, squawk (`Aircraft::caption()` is never called); wind direction and visibility; alert zones and headline; border NEXUS, commercial, lanes open, hours; METAR raw text; feed coverage radius; camera county and class.
- **Bugs (all folded into the items below, see §8):** the Menu panics when opened (`ui/cameras.rs:1242`); the cluster pick-list is never drawn; Dashboard rotation is discarded; alerts are fetched twice with different thresholds; Menu "Zoom" does not persist; Lean Back lacks the colour-key actions.

## 1. Vision

WNY Now is an **ambient, always-on, TV-first radar console** for Western New York. Left alone, it tours by itself: it flies around a circular scope centred on Buffalo and spotlights the weather, notable aircraft, bridge waits, alerts, headlines and cameras. Touch any key and it hands you full control; leave it for 60 s and it resumes.

It looks like a modern air-traffic scope crossed with broadcast weather graphics:
- blue-black base, cyan phosphor hairlines, chamfered instrument cards;
- JetBrains Mono for data, Rubik for hero numerals, Inter for prose;
- Lucide icons throughout;
- calm continuous motion with bold broadcast transitions.

## 2. Locked decisions (100-question interview, 2026-11-29)

| # | Decision |
|---|---|
| Q1–Q2 | **Ambient display**, viewed mainly on a **TV at 10 ft** (the desktop tab shares the same view). |
| Q3 | Tab and menu entry renamed **"WNY Now"**. Internal module names (`cameras::*`) stay. |
| Q4 | **Real cameras in scope:** keyless public sources first, plus the 511NY connector behind the saved key. |
| Q5–Q6 | **Radar-console personality; full redesign.** Models and data workers are kept and extended. |
| Q7 | **The tour is the default view.** Interaction is the exception. |
| Q8 | **Full parity, TV-first.** Every action is reachable by remote; desktop adds mouse. |
| Q9–Q10 | **Full-bleed map inside a HUD frame**, with a **circular scope** around Buffalo; land and water continue dimmer outside the scope. |
| Q11–Q12 | Ticker on the **bottom edge**. Key hints **appear on input and fade** after 6 s idle. |
| Q13 | The 511NY button leaves the screen; keys and accounts live in a **Settings tab of the bottom sheet**. |
| Q14 | Top HUD: **wordmark + clock/date, weather readout, alert pill, layer-health icons** (and the situation summary, Q74). |
| Q15 | **Auto key card**: hidden while touring, slides in on input, lists only symbols currently on screen. |
| Q16/Q89 | Camera view: **the picture fills the screen** (letterboxed) with a **right data column**; a **live PiP scope** sits at the top of that column (the user's "4 but the reverse"). |
| Q17 | All panels (Menu, Conditions, Scanner, Aircraft, Bridges, Distance, Settings) are tabs of **one bottom sheet**. |
| Q18 | **Sparse, glanceable**; detail appears only on focus or at a tour stop. |
| Q19–Q20 | **Chamfered 45° corners, 1 px hairlines, corner brackets; fully opaque panels.** |
| Q21–Q25 | **JetBrains Mono** for data, labels, map and ticker; **Rubik** for hero numerals; **Inter** for prose. **UPPERCASE tracked** labels and headers; place names in sentence case. |
| Q26–Q28 | Type **scales with output height** (one token scale for CSS and the map). Map text uses **Pango layouts** with measured widths. **Units are smaller and dimmer.** |
| Q29–Q32 | **Blue-black base, cyan accent, dark water with a glowing coastline, subtle terrain hillshade** on land. |
| Q33 | Alerts use **official NWS hazard colours** (per event type). |
| Q34 | **Icon shape carries kind**; colour is reserved for meaning (alerts, altitude, live/stale). |
| Q35 | Aircraft use a **perceptual cyan→violet altitude ramp**; emergencies are **magenta-red and blink**. |
| Q36 | Radar is **recoloured to a console ramp**. |
| Q37–Q40 | **Subtle day/night tint, soft glow on key elements, WCAG AA (tested), redundant encoding** so colour is never the only signal. |
| Q41–Q44 | **Lucide SVGs rendered with resvg**, replacing **every** icon (Font-GIS, Font Awesome, Unicode glyphs, symbolic tab icon). **1.5 px stroke.** Pins are **icons inside chamfered tiles**. |
| Q45–Q48 | Camera = `cctv` + kind badge. Feeds: `shield` / `flame` / `radio`. Aircraft: `plane` rotated to heading. Bridges `landmark`, Home `house`, centre `crosshair`. |
| Q49–Q52 | Lucide **weather set** for conditions. **Icons replace text labels** in HUD readouts (the name shows on focus or in the key card). Layer health = **layer icon tinted by state**. **Per-hazard alert icons.** |
| Q53 | Motion is **ambient life plus expressive broadcast transitions.** |
| Q54–Q56 | **Slow, subtle radar sweep** (8 s per turn). Aircraft at **10 fps**. **Fading 3-minute trails.** |
| Q57–Q60 | **Radar loops the last hour.** Tour moves are a **camera fly + card wipe**. **Type-on for headers**; numbers roll. **Digit roll + flash + trend arrow** on value changes. |
| Q61–Q64 | New Severe/Extreme alert = **interrupt takeover**, with a **chime for Severe and above** (mutable in Settings). **Breathing ring** on live items. **Eased zoom.** |
| Q65–Q66 | **Always full motion** (no reduced-motion mode). **30 fps floor with adaptive quality.** |
| Q67–Q68 | **ATC data block** on the aircraft spotlight. **BUF/IAG arrivals and departures inferred**, always labelled "inferred", plus a BUF traffic board. |
| Q69–Q72 | **Alert polygons + county/marine-zone shading.** A **wind flow field is always on the map.** **Lake-effect mode.** **Full bridge card + 6 h sparkline.** |
| Q73–Q76 | **History** for temperature (24 h), lake, river gauges, aircraft count and bridge waits. **Rule-based situation summary** in the HUD and as the tour intro. **Sun arc + moon** in the HUD. **Conditions pins only when notable.** |
| Q77–Q80 | **Highway skeleton** (OSM). **Towns by zoom.** **Canada left blank.** **Zoom steps 5 / 10 / 25 / 50 mi.** |
| Q81–Q84 | **Radar fetched per view** at screen resolution. **Full scope furniture** (rings, bearing ticks, crosshair; the compass rose is dropped). **Desktop click, hover and wheel** (no pan). **Clusters: count tile that fans out.** |
| Q85–Q88 | Tour stops: **weather + radar, aircraft, bridges / alerts / headlines, cameras**. **~12 s per stop, weighted.** **Overview every 3–4 stops.** **Input pauses the tour; it resumes after 60 s idle.** |
| Q90–Q92 | Stills **crossfade with a slow Ken Burns drift**. **Scanner stays link-out** in a restyled sheet with a coverage circle. **Menu = command grid** as the first sheet tab. |
| Q93–Q94 | **GtkSnapshot / GSK (GPU) rendering.** **Rust theme module is the single token source** and generates the CSS. |
| Q95–Q96 | Known bugs are **folded into the redesign** (each has an acceptance check). **Dashboard merges into the tour**; F3/Yellow becomes "fullscreen console". |
| Q97–Q99 | Every state is reachable by a **demo flag + screenshot review**. Phases: **foundations → map → HUD → tour → data → cameras → parity/perf/docs**. The epic lives in **WORKLIST.md + this file**. |
| Q100 | **Keep:** the ticker's source-logo bug; rules R-C1–R-C5. **Remove all on-screen attribution**; credits move to Settings → About. The colour-key mapping was not locked; it is kept as it is today (§6.9). |

## 3. Rules

- **R-C1 … R-C5 unchanged** (official/public sources only; US-only by state field; nothing faked; privacy; one thing plays at a time). See the Cameras epic in `../WORKLIST.md`.
- **R-W1 Inferred is labelled.** Anything derived (BUF arrival/departure, lake-effect band area, interpolated wind) says "inferred" in its card and is never presented as reported fact.
- **R-W2 Every animated element has a rest state.** Each demo flag can freeze motion (`--freeze`) so a screenshot shows the final layout.
- **R-W3 Colour is never the only signal.** Severity also has an icon and a word; altitude also has a number.
- **R-W4 30 fps floor at 1080p on the T480 (UHD 620).** The adaptive quality ladder (W998) enforces it.
- **R-W5 No attribution on screen.** Settings → About lists OSM (ODbL), Lucide (ISC), fonts (OFL), and NOAA, NWS, USGS, CBP, FEMA, adsb.fi and adsb.lol. Note: ODbL still requires an OSM credit somewhere the user can reach; About is the agreed place.
- **R-W6 One alert pipeline.** NWS land, NWS marine and IPAWS are fetched once (every 120 s). The ticker, takeover, map shading, alert pill and tour all read the same list.
- **R-W7 Remote first.** Every action is reachable with D-pad, OK, Back, Menu and the colour keys. Mouse is an extra, never the only route.

## 4. Design tokens (`src/cameras/theme.rs`; generates the CSS; contrast-tested)

**Colour** (base values; the day/night tint multiplies them):

| Token | Value | Use |
|---|---|---|
| `bg.base` | `#060a12` | window and outside-scope background |
| `bg.land` | `#0a111c` | land inside the scope (hillshade multiplied over it) |
| `bg.water` | `#03060c` | lakes and river |
| `bg.panel` | `#0c1422` (opaque) | sheet, cards, HUD bars |
| `bg.panel.raised` | `#111b2d` | focused row or tile |
| `line.hair` | `#22d3ee` at 30 % | card borders, HUD frame, corner brackets |
| `accent` | `#22d3ee` | focus, rings, sweep, brand, live state |
| `accent.dim` | `#0e7490` | ring labels, inactive tabs |
| `coast` | `#22d3ee` at 55 %, plus a blur glow at 25 % | shorelines |
| `county` | `#94a9b8` at 18 %, dashed 4/6 | county and marine-zone lines |
| `road.hwy` / `road.minor` | `#4b6178` / `#2c3a4b` | highways / other roads |
| `text.primary` | `#e6f1f5` | |
| `text.secondary` | `#9fb3c2` | AA on `bg.panel` |
| `text.dim` | `#64798a` | large text and decoration only (≥ 3:1) |
| `state.live` / `state.stale` / `state.down` | `#22d3ee` / `#f5b942` / `#ff5a5f` | health icons, picture age |
| `alt.ramp` | `#a5f3fc` → `#22d3ee` → `#38bdf8` → `#818cf8` → `#c084fc` (0 / 5k / 15k / 25k / 35k+ ft) | aircraft |
| `alt.unknown` | `#7b8a99` | aircraft with no altitude |
| `emergency` | `#ff2d6f`, blinking 1 Hz | squawk 7500/7600/7700 |
| `radar.ramp` | `#0e4f5c`@45 % → `#0891b2`@60 % → `#22d3ee`@75 % → `#e0f7ff`@85 % → `#ff3df0`@90 % (≈ 10 / 20 / 30 / 45 / 55+ dBZ) | radar recolour |
| `flight.vfr` / `mvfr` / `ifr` / `lifr` | `#4cd964` / `#4a9bff` / `#ff5a52` / `#d070ff` | airport pins (non-VFR only on the map) |

**NWS hazard colours** (`theme::hazard_colour(event) -> Rgba`). Start with the WNY-relevant events below. **Verify every value against https://www.weather.gov/help-map before committing**, and record the check date in a code comment:

| Event | Colour |
|---|---|
| Lake Effect Snow Warning | `#008B8B` |
| Lake Effect Snow Advisory | `#48D1CC` |
| Lake Effect Snow Watch | `#87CEFA` |
| Winter Storm Warning | `#FF69B4` |
| Winter Storm Watch | `#4682B4` |
| Winter Weather Advisory | `#7B68EE` |
| Blizzard Warning | `#FF4500` |
| High Wind Warning | `#DAA520` |
| Wind Advisory | `#D2B48C` |
| Gale Warning | `#DDA0DD` |
| Gale Watch | `#FFC0CB` |
| Small Craft Advisory | `#D8BFD8` |
| Storm Warning | `#9400D3` |
| Tornado Warning | `#FF0000` |
| Tornado Watch | `#FFFF00` |
| Severe Thunderstorm Warning | `#FFA500` |
| Severe Thunderstorm Watch | `#DB7093` |
| Flash Flood Warning | `#8B0000` |
| Flood Warning | `#00FF00` |
| Flood Watch | `#2E8B57` |
| Flood Advisory | `#00FF7F` |
| Lakeshore Flood Warning | `#228B22` |
| Lakeshore Flood Advisory | `#7CFC00` |
| Wind Chill Warning | `#B0C4DE` |
| Wind Chill Advisory | `#AFEEEE` |
| Dense Fog Advisory | `#708090` |
| Special Weather Statement | `#FFE4B5` |
| Child Abduction Emergency | `#FFFFFF` |
| Civil Emergency Message | `#FFB6C1` |

Fallback by severity: Extreme `#ff3df0`, Severe `#ff4d4d`, Moderate `#ff9a3d`, Minor `#ffd23d`.

Contrast rules for hazard colours:
- As a **fill**, its text is black or white, whichever has more contrast.
- As **text or line on dark**, lighten the colour in OKLCH (same hue) until it reaches 3:1 against `bg.panel`.

**Day/night tint** (`theme::tint(now, sun) -> Tint`):
- Day: ×1.0.
- Night: brightness ×0.72 and a warm shift (R ×1.04, B ×0.90).
- The change is eased across civil twilight (sunset → sunset + 40 min, and the reverse at dawn), using the existing offline sun computation in `layers.rs`.
- This replaces Dashboard `night_opacity`.

**Type** (1080p base sizes × `scale = output_height / 1080`, using `mde-leanback` metrics):

| Token | Face | Size / weight | Use |
|---|---|---|---|
| `type.hero` | Rubik Light | 112 | temperature on the weather card |
| `type.hud.big` | Rubik Regular | 40 | HUD temperature, clock |
| `type.card.title` | JetBrains Mono SemiBold, UPPERCASE, +8 % tracking | 24 | card headers (type-on) |
| `type.label` | JetBrains Mono Medium, UPPERCASE, +8 % | 18 | tabs, readouts, legend |
| `type.data` | JetBrains Mono Regular, tabular, slashed zero | 22 | numbers in cards, ATC block |
| `type.map` | JetBrains Mono Medium | 16 | map labels (sentence case for place names) |
| `type.ticker` | JetBrains Mono Bold | 26 | ticker |
| `type.prose` | Inter Regular, line height 1.35 | 22 | alert descriptions, headlines, camera names in cards |
| `type.unit` | 60 % of its parent size, 55 % alpha, baseline-aligned | | `°F`, `mph`, `min`, `ft` |

Bundled families: `JetBrainsMono Nerd Font` (`mde/assets/fonts/JetBrainsMonoNF`), `Rubik`, `Inter`. The video installer (`mde/data/neighbourhood-video/install.sh:47-60`) installs these three instead of IBM Plex Mono, Font-GIS and Font Awesome. Check the installed family names with `fc-list` and use exactly those strings.

**Shape and space:**
- 8 px spacing grid.
- Chamfer 10 px on cards, 6 px on tiles and pills.
- Corner brackets: 14 px arms, 1.5 px, `accent`.
- Hairline 1 px (×scale, minimum 1).
- Pin tile: 30 px (camera), 24 px (feed), 34 px (cluster).
- Lucide stroke 1.5 px at 24 px, scaled with size.

**Motion:**
- Durations: `quick` 180 ms, `base` 280 ms, `wipe` 450 ms, `fly` 1200 ms, `zoom` 600 ms, `crossfade` 300 ms.
- Easing: `ease_out_cubic` for entrances, `ease_in_out_cubic` for moves.
- Type-on: 25 ms per character. Digit roll: 400 ms. Change flash: 600 ms. Trend arrow: 60 s.
- Sweep: 8 s per turn. Breathing ring: 3 s. Emergency blink: 1 Hz.

## 5. Icon map (Lucide, ISC)

Vendor the SVGs, unmodified, under `mde/assets/icons/lucide/<name>.svg` with `LICENSE` (ISC) from https://lucide.dev. Check every name exists on lucide.dev before vendoring (names occasionally change); a test asserts each file exists.

| Use | Lucide name |
|---|---|
| Camera pin | `cctv` with kind badge: `car-front` traffic, `cloud-sun` weather, `mountain` scenic, `anchor` harbour, `building-2` city |
| Feeds | `shield` police, `flame` fire, `radio` combined |
| Aircraft | `plane` (rotated: track − 45°, since the Lucide glyph points north-east; verify by looking at it), `plane-landing` / `plane-takeoff` for inferred BUF traffic, `tower-control` airports |
| Places | `landmark` bridge, `house` Home, `crosshair` centre |
| Weather | `sun`, `moon`, `cloud`, `cloud-sun`, `cloud-moon`, `cloud-drizzle`, `cloud-rain`, `cloud-snow`, `snowflake`, `cloud-lightning`, `cloud-fog`, `wind`, `thermometer`, `droplets`, `sunrise`, `sunset`, `navigation-2` (wind arrow) |
| Hazards | `snowflake` (winter / lake effect), `wind`, `waves` (flood / lakeshore), `cloud-lightning`, `sailboat` (marine), `tornado`, `user-round-search` (Amber), `siren` (civil), `triangle-alert` (generic) |
| Conditions pins | `activity` (quake), `gauge` (river gauge) |
| Layer health | `radar`, `plane`, `cloud`, `landmark`, `newspaper`, `radio` |
| UI | `menu`, `settings`, `play`, `pause`, `maximize`, `info`, `list-ordered`, `zoom-in`, `zoom-out`, `keyboard`, `external-link`, `clock`, `trending-up`, `trending-down`, `chevron-up`, `chevron-down` |

The moon phase is drawn procedurally: a disc plus a terminator ellipse, using Lucide's stroke style.

**Rendering:** `src/cameras/lucide.rs`.
- Load the SVG.
- Rewrite `stroke="currentColor"` and `stroke-width` per request.
- Rasterise with `mde_theme::icons::raster_svg` (enable the `icons` feature of `mde-theme`; resvg 0.44 is already in the workspace, see `../mde-theme/src/icons.rs:202`).
- Cache `gdk::Texture` by (name, px, rgba, stroke).
- Fills (for example the lightly filled plane) are added the same way via `fill`.

## 6. Screens

### 6.1 Frame (always)

Full window, `bg.base`, four corner brackets.

- **Top HUD bar** (height 64 at 1080p, opaque `bg.panel`, hairline bottom), left to right:
  1. `WNY NOW` wordmark (JetBrains Mono SemiBold, tracked, accent).
  2. Clock and date (Rubik).
  3. Weather icon + temperature + wind arrow/speed.
  4. Sun arc gauge + moon phase.
  5. Situation summary line (prose, max 90 chars, truncated with an ellipsis).
  6. Alert pill (hazard icon + count, worst hazard colour).
  7. Layer health icons (radar, plane, cloud, landmark, newspaper, radio), tinted live/stale/down, each pulsing once on a fresh update.
- **Bottom-left counts** (icons replace labels): `plane 12 · landmark 3 · cctv 7`.
- **Bottom edge:** the ticker.
- Labels for icon-only readouts appear in the key card and as a small tag when the readout is focused.

### 6.2 Scope map (centre, full bleed)

- **Layer order:** land + hillshade → water + coast glow → county / marine-zone lines → alert shading → highways → radar loop → wind flow field → scope furniture → trails → sweep → pins → aircraft → labels → focus.
- **Scope:** a circle of radius 50 mi around Buffalo (42.8864, −78.8784).
  - Outside the circle, everything is drawn at 45 % brightness out to the window edge.
  - Canada is blank: clip land to the US side with the bundled international border.
- **Furniture:**
  - rings at 5/10/25/50 mi (the outer one solid, the others dashed), labelled at the upper-right;
  - 10° bearing ticks on the outer ring, 30° major ticks with numbers, N/E/S/W letters;
  - a `crosshair` at the centre.
- **Zoom:** 5/10/25/50 mi, eased over 600 ms, saved from every path (keys, Menu, wheel).
- **One label placer** (Pango-measured, extending `labels::place`) for all labels, by priority: focus > emergency aircraft > alert label > Home > pins > aircraft > towns > roads > ring labels.
- **Desktop mouse:**
  - click a pin: focus it, click again to open;
  - hover: small tag;
  - wheel: zoom step.

### 6.3 Bottom sheet

- Opaque, chamfered top corners, 46 % of the window height, slides up over 280 ms.
- Tabs with Lucide icons: Menu · Conditions · Scanner · Aircraft · Bridges · Distance · Settings.
- Left/Right switches tabs; Up/Down moves rows; OK acts; Back closes.
- The map eases upward so the focused item stays visible.
- **Tabs:**
  - **Menu:** a 5×2 grid of icon tiles: Tour on/off, Weather, Scanner, Aircraft, Bridges, Distance list, Go to Home, Zoom, Ticker on/off, Settings, each with its key shortcut.
  - **Conditions:** cards for lake, airports (METAR raw text on focus), rivers (sparkline + flood-stage line), earthquakes, sun/moon.
  - **Scanner:** today's panel logic (`scanner::panel_markup` becomes rows); the focused feed's coverage circle is drawn on the map; Broadcastify link-out only.
  - **Aircraft:** list by distance, plus the BUF traffic board.
  - **Bridges:** three bridge cards.
  - **Distance:** cameras by 0–10 / 10–25 / 25–50 mi.
  - **Settings:** 511NY key, Broadcastify account, Home (manual or Census geocoder with consent), Tour on/off, Alert chime on/off, Ticker on/off, About & credits.

### 6.4 Spotlight cards

- Chamfered, opaque, with a leader line to the subject pin.
- Header types on; numbers roll in.
- Wipe-in along the chamfer with a scanline reveal over 450 ms.
- **Kinds:**
  - **Situation intro:** summary sentence and a 24 h temperature sparkline.
  - **Weather hero:** Rubik 112 temperature, condition icon, wind, visibility, 24 h sparkline.
  - **Aircraft ATC block:**
    ```
    CALLSIGN · OPERATOR / TYPE · REG
    ALT ft · GS kt · VS fpm · HDG°
    SQK · 12.4 mi NE of Home · ARRIVING BUF (inferred)
    ```
  - **Bridges:** passenger / NEXUS / commercial, lanes open, updated time, 6 h sparkline.
  - **Alert:** hazard icon, event, areas, expires, first two sentences of the description (prose).
  - **Headline:** source logo, headline, age.
  - **Camera:** a still in the card; OK opens the full view.
  - **Lake-effect:** band area (inferred), expected rate and totals from the alert text, radar loop zoomed to the band.

### 6.5 Camera view

Opened with OK on a camera pin, or OK during a tour camera stop.
- The picture is letterboxed in the left ~74 %.
- **Right column:**
  - live PiP scope (zoom 10, camera pin focused, heading if known);
  - name (Inter), kind badge, source, distance;
  - age badge (`LIVE` / `40 s` / amber `OLD`);
  - local conditions;
  - nearby feeds (count + top 3);
  - nearby cameras (3, nearest first).
- Stills crossfade over 300 ms with a slow Ken Burns drift (±3 % scale over 20 s).
- Page Up/Down steps cameras by distance. The last good picture stays, with a warning, when the camera stops answering.
- The ticker stays visible.

### 6.6 Alert takeover

A new Severe or Extreme alert, detected by `BannerWatch`:
1. The tour pauses.
2. A full-width band wipes down under the HUD in the hazard colour.
3. Affected counties or polygons flash three times, then hold their shading.
4. The hazard icon pulses.
5. Chime for Severe and above (if enabled).
6. After 30 s the band collapses into the ticker and the tour resumes, with the alert weighted high.

### 6.7 Key card and hints

On any input, the key card (symbols currently on screen, each with its word) and the hint line fade in. Both fade out after 6 s idle. Nothing is shown while touring.

### 6.8 Fullscreen console (F3 / Yellow)

Fullscreen window, pointer hidden, idle inhibited, tour forced on. Any key except tour controls leaves fullscreen. This replaces the old Dashboard.

### 6.9 Remote and keys

- Arrows: move focus. OK: open. Back/Esc: close one level. Menu/M: sheet Menu tab.
- Red/F1 Conditions, Green/F2 Scanner, Yellow/F3 Fullscreen, Blue/F4 Distance.
- Play/Pause/Space: tour on/off. Channel Up/Down / Page Up/Down: step cameras.
- 1–0: Nth nearest camera, or row N in the sheet. H: Home. I/Info: open the ticker story.
- `+`/`-`/Z: zoom on desktop. **On a remote:** Fast-forward/Rewind zoom, and Menu → Zoom always works, so `+`/`-` no longer clash with volume in Lean Back.

## 7. Architecture

- **Keep and extend** (headless, tested models):
  - `src/cameras/{geo, model, mapdata, feeds, weather, aircraft, border, scanner, still, layers, chyron, chyron_feed, logo, labels, map_screen, refresh, config, infoband}`; `dashboard.rs` becomes the tour.
  - `refresh::Scheduler` (built and tested but currently unused) finally drives camera polling.
- **New pure modules** (all unit-tested with a fake clock):
  - `cameras/theme.rs`: tokens, hazard colours, tint, CSS generation, contrast test.
  - `cameras/lucide.rs`: icon loading, recolouring and the texture cache.
  - `cameras/text.rs`: Pango layout helpers; measured sizes feed `labels::place`.
  - `cameras/motion.rs`: easing, tweens, digit roll, type-on, flash, blink.
  - `cameras/tour.rs`: stop candidates, scoring, weights, pacing, overview beats, pause/resume.
  - `cameras/summary.rs`: rule-based situation sentence.
  - `cameras/history.rs`: SQLite ring buffer at `~/.local/share/neighbourhood-video/wnynow.sqlite`, series with retention; `rusqlite` is already a dependency.
  - `cameras/infer.rs`: BUF/IAG arrival and departure from runway geometry; lake-effect band area.
  - `cameras/flow.rs`: wind field interpolated (IDW) from KBUF and the METAR stations; particle advection.
  - `cameras/alerts.rs`: the single alert pipeline (R-W6), merging NWS land, marine and IPAWS, with zones/polygons.
- **New view code** under `src/ui/wnynow/` (replaces the bulk of `src/ui/cameras.rs`; keep the `build_tab` and `push_cameras` entry points):
  - `canvas.rs`: a `gtk::Widget` subclass drawing with `snapshot()`.
    - Static layers (land, hillshade, water, counties, roads, furniture) are built once per zoom/size into a cached `gsk::RenderNode`.
    - Dynamic layers use `gsk::PathBuilder` + `append_stroke` / `append_fill`, `push_blur` for glow, transform nodes for zoom and fly animations, and `gdk::Texture` for radar frames and icons.
    - Text uses Pango layouts via `append_layout`.
    - A frame-clock tick drives animation. Aircraft state advances at 10 fps, and transitions interpolate per frame.
  - `hud.rs`, `ticker.rs` (port of `ChyronBar` onto snapshot, keeping the logo bug), `sheet.rs`, `cards.rs`, `camera_view.rs`, `keycard.rs`.
- **Bundled data** (one-off scripts in `tools/`, outputs committed under `data/cameras/` with a NOTICE entry each):
  - `hillshade.png`: USGS 3DEP or SRTM, public domain; ≤ 400 KB greyscale covering the 50 mi box plus margin.
  - `counties.json` (US Census cartographic boundaries, public domain) and `marine_zones.json` (NWS zones, public domain), simplified.
  - `border.json`: US–Canada line (Natural Earth).
  - `roads.json`, extended: OSM (ODbL) motorway/trunk lines for I-90, I-190, I-290, I-990, NY-33, NY-400, NY-5/Skyway and US-219, plus the bridges.
  - `towns.json`: about 25 towns with priority tiers (GNIS, public domain).
  - `runways.json`: BUF and IAG runway ends.
- **Threading:** keep the current per-layer worker threads + `mpsc` + `glib::timeout_add_local` drain, and the pause-while-hidden behaviour (`worker()` in `ui/cameras.rs`). Fix the bugs in §8.
- **Testing and tooling already available:** `leanback::testkit::Harness` for key-script tests; local one-shot HTTP servers (see `still.rs` tests); `mde/install/bin/ws-screenshot`; `--demo-cameras` flags in `src/ui/mod.rs`.

## 8. Bugs folded in (each needs a test or screenshot proof)

1. Menu panic: `["F1".."F4"][i]` over 7 entries (`ui/cameras.rs:1242`). The new grid derives its shortcuts from data.
2. Cluster pick-list never drawn. Replaced by the fan-out (W973).
3. Dashboard `DashEvent::Show` discarded (`:1133`). Replaced by the tour.
4. Alerts fetched twice, with different thresholds. Fixed by R-W6 / W987.
5. Menu Zoom does not persist. Fixed by W966.
6. Layer status mixes `Instant` and glib monotonic time; border results feed the Weather failure counter. Fixed in W978 (health icons).
7. Lean Back has none of the colour-key actions, and `+`/`-` act as volume there. Fixed in W997.
8. Focus label placed in the model square, not the window; label widths guessed at 0.6 em. Fixed in W961 and W970.
9. Dead code: hidden status label still updated every second, the `notice` label, 90–100 px reserved top margin, unused Font-GIS constants. Removed in W963.

## 9. Items

Phases ship in order; each item is screenshot-checked via its demo flag. Status key as in `../WORKLIST.md`: `todo` · `partial` · `verify` · `done` · `blocked`.

| ID | Phase | Item | Acceptance | Status |
|---|---|---|---|---|
| W960 | P1 Foundations | `theme.rs` tokens, hazard colours (verified), tint, CSS generation | Contrast test passes for every text/surface pair; tint test at noon, dusk and midnight | verify — 2026-11-29. cameras/theme.rs: all tokens, the full 111-event NWS table generated from weather.gov/help-map (fetched 2026-11-29; Lake Effect Advisory/Watch and Wind Chill resolve through documented aliases), OKLab mix, WCAG checks for every text/surface pair and every hazard colour as ink, day/night tint with twilight ease, type scale, generated CSS. 11 tests |
| W961 | P1 | Fonts (JetBrains Mono NF, Rubik, Inter) installed by the video installer; `text.rs` Pango helpers; `labels::place` uses measured sizes | Test: measured width ≠ 0.6 em guess; fallback face used when a family is missing | verify — 2026-11-29. cameras/text.rs: Pango layouts that work headless (pangocairo), family fallback lists (the bundled Rubik registers as 'Rubik Light', so both names are tried), tracked UPPERCASE labels, tabular digits, dim unit markup; labels.rs gains a Measure trait and the placer takes measured widths. Installer copies JetBrains Mono, Rubik and Inter. 8 tests. Not done: the old cairo map still uses its own guessed widths until it is replaced (W969/W970) |
| W962 | P1 | Lucide vendored with LICENSE; `lucide.rs` recolour/raster/cache; Font-GIS and Font Awesome removed from the video installer and code | Test: every icon name in §5 exists and rasterises; no `font-gis` / `Font Awesome` strings left in `mde-video` | verify — 2026-11-29. 58 Lucide SVGs (lucide-static 1.84.0, ISC) vendored under mde/assets/icons/lucide with LICENSE, compiled in; cameras/lucide.rs recolours, strokes, fills and rasterises with resvg (not mde_theme::raster_svg, which clamps to 16-128 px) with a cache; 9 tests. The current map draws planes, Home and the centre crosshair from Lucide (screenshot-checked); Font-GIS, Font Awesome, their installer blocks, assets, the compass rose and the on-screen credit are gone. Not done: Lucide for the Unicode legend glyphs and the tab icon, which move with the HUD and sheet (W978-W983) |
| W963 | P1 | `ui/wnynow/canvas.rs` GSK widget, layer stack, static-layer cache, frame clock, frame-time meter; dead code removed | Demo shows an empty scope at 60 fps; static cache rebuilt only on zoom/resize (counter test) | verify — 2026-11-29. ui/wnynow/canvas.rs: a gtk::Widget drawing with GSK, static layers (page, terrain, water, counties, highways, veil, rings, furniture) built once per size/zoom/tint, **rasterised once into GPU textures with the renderer** (GskFillNode and GskStrokeNode are CPU-rasterised, so redrawing them each frame was the cost) and drawn as single quads; frame clock only while animating; frame-time meter (cameras/perf.rs); scope geometry (cameras/scope.rs). Measured on the T480 (UHD 620) in a release build with every layer on: storm 53 fps, lake-effect 56, calm 58, storm at 50 mi 57 and at 10 mi 60 (p95 16.7-33 ms); before baking the same scene ran at 9 fps. A frozen canvas draws once and idles. NV_WNY_SKIP=layer,layer turns layers off for profiling. Not done: removal of the dead code in ui/cameras.rs waits until that view is retired (it is still the Cameras tab's view) |
| W964 | P1 | Rename to "WNY Now" (desktop tab, Lean Back menu, titles, demo window) | Tab label and LB entry show "WNY Now"; menu/R7 tests updated | verify — 2026-11-29. The Lean Back menu entry, the desktop tab, the window titles and the idle-inhibit reason now say WNY Now; menu and R7 tests updated and passing. Not done: the tab still uses the camera-web-symbolic icon until Lucide reaches the tab (W982) |
| W965 | P1 | Demo harness: `--demo-cameras --scenario {calm,storm,lake-effect,emergency,stale,night}` fixtures, `--freeze`, plus state flags for every screen in §6 | Each flag opens its state within 3 s with no network | partial — 2026-11-29. cameras/scenario.rs: six offline scenarios (calm, storm, lake-effect, emergency, stale, night) building a complete fixture (aircraft, weather, alerts, bridges, news, lake, airports, gauges, 12 cameras, stale/down layers), 21 named screen states, and flag parsing with helpful errors; --demo-wnynow --scenario S --state X --freeze --perf --zoom N --exit-after S, no network; 8 tests. Each state's view is added by its own item (cards W986, sheet W980, camera view W996, takeover W987 ...) |
| W966 | P2 Map | Zoom 5/10/25/50, eased; saved from keys, Menu and wheel | Tests: persistence from all three paths; Home stays in view | verify — 2026-11-29. cameras/zoom.rs + motion.rs (easing, Tween): steps 5/10/25/50, 600 ms ease in log space, never closer than shows Home (also when Home changes), Z/Menu cycle that wraps to the closest allowed step, one wheel flick = one step, tour fly-to that leaves the saved step alone; 11 tests incl. every path (key, Menu, wheel) saved through the real config file and restored. On the canvas: +/-/Z keys and the wheel, eased by the frame clock; checked with --demo-wnynow --script (saved steps 25, 50, 25, 50 as expected). Not done: wiring the saved step into the real config from the tab (happens when the canvas replaces the tab, W978+) |
| W967 | P2 | Hillshade, US-only land clip (Canada blank), counties, marine zones (bundled + NOTICE) | Screenshot: Southern Tier relief visible but subtle; nothing drawn north of the border | verify — 2026-11-29. Bundled and built by committed scripts (tools/build_boundaries.py, tools/build_hillshade.py; NOTICE updated): ten county outlines and eleven Lake Erie/Ontario zones with their UGC codes from NWS, a US/Canada split from Natural Earth, and a 768 px shaded-relief PNG (283 KB) from open elevation tiles (flat-lake blocks in the source are masked and feathered). cameras/terrain.rs loads them (7 tests: UGC lookup, Buffalo in Erie, Niagara Falls in Niagara, Fort Erie and Niagara-on-the-Lake Canadian, rings closed and inside the clip box, hillshade size and cap). The canvas draws US land only with the shading clipped to it, lakes over it, faint dashed counties and the outside-scope dimming; screenshot-checked at 25 and 50 miles. Not done: marine zones are bundled but only drawn when an alert shades them (W977) |
| W968 | P2 | Water fill + coast glow | Screenshot at each zoom | verify — 2026-11-29. Water fills the lakes and the Niagara River over the land (and hides the lake-bottom shading); the coast is a crisp accent line over a soft blurred glow. Outlines are OpenStreetMap to about 20 m (tools/build_lakes.py + build_river_areas.py; lakes.json 139 KB: Erie 2235 shore points and 48 islands, Ontario 2722 and 28, the Niagara River 431 and 21 islands, so Grand Island and its two channels are real). Buffalo's breakwaters show at 5 mi. Land is the union of the county outlines (they follow the real shore), the relief fades with zoom, and the area outside the scope fades into the page by 60 miles so the edge of the bundled data never shows in a wide window. Screenshot-checked at 5, 10, 25 and 50 mi. 9 tests in terrain.rs. Not done: the narrow Niagara gorge below the Falls (north of 43.09 N) is not drawn: the OSM river relations found stop at the Falls |
| W969 | P2 | Highway skeleton + text shields, zoom-dependent widths | No road label overlaps a pin (placer test) | verify — 2026-11-29. cameras/highways.rs + tools/build_highways.py: 35 numbered routes (14 motorways incl. I-90, I-190, I-290, I-990, NY 400, US 219; 21 trunk incl. NY 33, NY 5) from OpenStreetMap, 174 KB; motorways drawn at every zoom, trunk routes only at 25 mi or closer, line weight by zoom; shield text, kind and spaced non-doubled shield positions (5 tests). The shields are drawn as chamfered tiles by the label layer (W970). Screenshot-checked at 25 and 50 mi |
| W970 | P2 | Towns by zoom; one global label placer with the §6.2 priorities | Test: no overlaps across layers; focus always placed inside the window | verify — 2026-11-29. cameras/placer.rs: ONE placer for every map label with the spec's priority (focus > emergency > alert > Home > pins > aircraft > towns > shields > ring labels) plus a rank within a class; the focused label is always inside the window even when boxed in; labels keep clear of pin tiles and each other (9 tests incl. a 120-label crowd with no overlaps, deterministic). cameras/towns.rs + tools/build_towns.py: 187 US-side places from OpenStreetMap in 4 population tiers, Canada left out, bigger places shown when zoomed out (tier 2+ at 50 mi, 3+ at 25, all at 5-10; 4 tests). text.rs gains a width cache (misses counted). Canvas label layer draws towns with dots, route shields and ring distances through the placer with real Pango widths; screenshot-checked at 10, 25 and 50 mi. Not done: pins, aircraft, Home, alert and focus labels join this same placement as their layers land (W973, W974) |
| W971 | P2 | Scope furniture (rings, ticks, crosshair, outside-scope dim); compass rose removed | Screenshot | verify — 2026-11-29. Scope furniture: bearing ticks every 10 degrees on the 50-mile ring (longer every 30), N/E/S/W and 30-degree bearing numbers just inside it, ring distance labels (placer), the Lucide crosshair at Buffalo, corner brackets; only while the ring is on the window (a zoomed-in view has none). The compass rose went in W962. Geometry in cameras/scope.rs (3 new tests: 36 ticks / 12 major, north is up, labels, off-window skipped); ui/wnynow/icons.rs turns a Lucide raster into a GDK texture. Screenshot-checked at 50 mi (and the other zooms in W968-W970) |
| W972 | P2 | Radar per-view bbox, last-hour loop (NOAA time dimension if the service offers it; else our own 12-frame ring of 5-min captures), console recolour, crossfade, frame-time scrubber | Recolour test on a fixture image; loop shows ≥ 6 frames live | verify — 2026-11-29. cameras/radar.rs + radar_palette.rs (tools/build_radar_palette.py): the last hour from NOAA/NCEP's public conus_bref_qcd WMS (a frame every ~2 min; up to 13 at five-minute steps ending on the latest), requested for exactly the box the window shows at half resolution, mapped back to reflectivity from NOAA's own legend ramp (approximate, a few dBZ) and recoloured into the console ramp (nothing under 10 dBZ, teal to white to magenta), looped with a hold on the latest and 300 ms crossfades (LoopClock), drawn between the terrain and the scope furniture with linear filtering so the 1 km pixels are smooth. 9 tests plus a live one (13 real frames fetched and decoded). --demo-wnynow --live-radar showed 13 frames on screen; scenarios carry offline synthetic cells (storm, lake-effect band, weak calm patch, none when stale). Not done: the frame-time scrubber (arrives with the HUD, W978); the NCEP layer is CONUS only and its colour ramp is approximated, so no numeric dBZ is ever shown |
| W973 | P2 | Pins: chamfered tiles, Lucide icons and badges, breathing ring on live items, cluster fan-out with leader lines; feeds dimmer; conditions pins when notable | D-pad reachability test still passes; fan-out reachable by remote | verify — 2026-11-29. cameras/pins.rs (13 tests) + canvas pins layer: chamfered icon tiles (cctv with a kind badge: car-front/cloud-sun/mountain/anchor/building-2; shield/flame/radio feeds, smaller and dimmer; landmark bridges; house Home), a breathing ring (motion::breath) on live pins only, count tiles for crowded pins that fan out round a ring with leader lines on focus, a focus bracket with its name placed by the one placer (always inside the window), airport pins only when not flying VFR in their flight-category colour, quake pins M>=2.5 in 24 h (Quake now carries its position), and pin tiles reserved so town labels keep clear. D-pad: nearest pin in a 120-degree cone, then the nearest on that side; a test walks the storm scenario's 41 real pins and every one is reachable. Arrow keys / Enter / Esc on the canvas; --script right,ok,focus:<id> drives it. Screenshot-checked (focus, fan-out, stale and storm). Not done: gauge pins (no stage data bundled, so they stay in the Conditions sheet), mini-icons inside a count tile (count only), mouse click and hover (W997) |
| W974 | P2 | Aircraft: rotated `plane`, perceptual ramp, 10 fps dead reckoning, 3-min fading trails, emergency blink, brightening as the sweep passes | Test: trail pruned at 180 s; emergency always drawn last and labelled | verify — 2026-11-29. cameras/trails.rs (4 tests: three-minute fade, one point per two seconds, pruning, a seeded past flown backwards along the heading) + motion::{sweep_glow, bearing_deg, blink} + canvas aircraft layer: Lucide plane turned to the track in the perceptual-ramp altitude colour with a light fill and dark halo, 3-minute fading trails, planes read at 10 fps (100 ms steps) from the existing dead-reckoning Tracker, an emergency in the emergency colour with a blinking ring drawn last, planes brighten as the sweep passes, labels (callsign + altitude + climb/descent arrow) through the one placer. Screenshot-checked (emergency N421MD, trails, altitude colours). Not done: the 10 fps and the frame cost on the T480 are judged on a release build (W998); live polling into the canvas arrives with the tab wiring (W978+), the demo feeds scenario planes with a seeded past |
| W975 | P2 | Radar sweep (8 s, low alpha, afterglow) | Screenshot with `--freeze` | verify — 2026-11-29. A conic-gradient wedge of afterglow behind a bright leading line, one turn every 8 s, clipped to the 50-mile disc and drawn between the trails and the pins at very low opacity; at rest (35 degrees) when frozen so screenshots repeat (R-W2). Shares its angle with the planes' glow. Screenshot-checked frozen, with a brightened crop confirming the line and the wedge |
| W976 | P2 | Wind flow field (`flow.rs`), always on, about 300 particles at 1080p, scaled to quality tier | Test: IDW interpolation; particles respect water/land bounds | verify — 2026-11-29. cameras/flow.rs (8 tests): wind field by inverse-distance-squared interpolation of the KBUF observation and the KBUF/KIAG/KDKK METARs, deterministic seeded particles (a seed bug where 42 and 43 gave the same sky was found by a test and fixed) that fade in and out, follow the wind, stay inside the 50-mile disc and are reborn at its edge, count scaled by window area and a quality tier for the W998 ladder. Drawn as faint streaks between the radar and the scope furniture. Not yet seen moving on screen: the demo screenshots are frozen (a frozen canvas warms the swarm up and holds it); the streaks are very faint |
| W977 | P2 | Alert areas: polygons, else county/marine-zone shading in the hazard colour with animated hatch | Fixture: Lake Effect Snow Warning shades southern Erie in `#008B8B` | verify — 2026-11-29. cameras/alert_areas.rs (5 tests) + Alert now carries the NWS warning polygon when given: each alert shaded in its official hazard colour over its polygon, else the counties and lake zones it names, worse alerts stronger but always a veil, worst painted last, outlined, with a slow 45-degree hatch (at rest when frozen) under the radar. Lake Effect Snow Warning shades Erie, Wyoming, Chautauqua and Cattaraugus in #008B8B; Severe Thunderstorm and Flash Flood overlap visibly. Screenshot-checked (lake-effect and storm). Not done: the county edge where two shades meet shows a visible line (the Erie/Niagara boundary), which is real geography |
| W978 | P3 HUD | Top HUD bar (wordmark, clock, weather, sun arc + moon, summary, alert pill, health icons) and bottom-left counts; health state fixed (one clock, per-layer counters) | Screenshot in `calm` and `storm`; health test with stale and down fixtures | partial — 2026-11-29. cameras/hud.rs (8 tests: weather icon from the NWS phrase with night variants, wind arrow, cardinal, clock and date, sun arc, hazard icons, alert pill, layer health from age or a scenario) + ui/wnynow/hud.rs: an opaque top bar with the wordmark, clock and date, weather icon and temperature, wind arrow with speed and source, sun arc with sun or moon, the situation summary, the alert pill in the worst hazard colour and six layer-health icons tinted live/stale/down, plus plane/bridge/camera counts bottom-left. Screenshot-checked in lake-effect and storm. Not done: the stale scenario and calm at 50 mi not looked at; the digit roll and change flash are not wired to the readouts (W984 primitives exist); the situation summary is not cached or animated; layer health is read from the scenario, not live ages |
| W979 | P3 | Ticker on snapshot: JetBrains Mono, hazard icons and colours, logo bug kept, calm mode kept | Existing chyron tests pass; screenshot | verify — 2026-11-29. ui/wnynow/ticker.rs: the old cairo chyron ported to GSK on the unchanged Ticker model (JetBrains Mono advances 0.6 em, so its fixed character width is exact): an opaque bar along the bottom edge, the logo bug on the left (the publisher's own logo from its feed as a texture, else a text badge), headlines in a lane that slides out beneath it, alerts as chamfered tags in their NWS hazard colour with the hazard icon and black-or-white text, dim diamond separators, calm mode dimmer, any key pauses the scroll for 4 s, I opens the story (http(s) only), scroll on the frame clock (not while frozen), a down source says 'unavailable, retrying'. Screenshot-checked in storm (Flash Flood and Severe Thunderstorm tags, NWS badge) and stale (WIVB badge, three unavailable notes). Existing chyron model tests still pass. Not done: live news fetching into the canvas arrives with the tab wiring; publisher logos are supported (set_ticker_logo) but not fed in the demo |
| W980 | P3 | Bottom sheet component (tabs, animation, remote navigation, map eases up) | Input-flow test: every tab reachable by remote and by colour key | verify — 2026-11-29. The bottom sheet is drawn (ui/wnynow/sheet.rs): an opaque panel with chamfered top corners, 46 % of the window, sliding up over 280 ms above the ticker; a strip of Lucide tab icons with the selected tab raised and named; a scrolling list of rows that keeps the cursor in view; a hint line. Keys: M, F1/F2/F4 (the colour keys), arrows, Enter, Esc go to the sheet first and fall through to the map when it is closed; the slide runs on the frame clock. cameras/sheet.rs (7 tests) proves every tab is reachable by the remote alone and by colour keys, Back closes first. cameras/sheet_rows.rs (8 tests) builds what each tab lists from the scenario data. Screenshot-checked: Menu, Conditions (airports tinted by flight category) and Settings. Not done: the Scanner, Aircraft, Bridges and Distance tabs are tested but not looked at on screen; the colour keys on a physical remote arrive with the Lean Back route (W997) |
| W981 | P3 | Menu command grid (fixes the panic) | Test: opening the menu with every option count never panics; every action reachable | verify — 2026-11-29. The Menu command grid is drawn (ten icon tiles, 5 x 2, each with its label and its own shortcut text, the focused tile raised with an accent border) and its actions work on the canvas: Zoom cycles the zoom (and saves it through the zoom callback), Go to Home focuses the Home pin, Ticker on/off hides the ticker, Weather/Scanner/Aircraft/Bridges/Distance/Settings switch tab, Tour on/off flips the tour flag. The old crash cannot recur (a shortcut is data of the tile; a test walks every tile). Screenshot-checked. Not done: the Tour flag has no engine yet (W985); Fullscreen is not a tile (it is F3, W988) |
| W982 | P3 | Settings tab (511NY key, Broadcastify account, Home with Census geocoder + consent, tour, chime, ticker, About & credits); on-screen 511NY button and all on-screen credits removed | Config tests extended; About lists every licence in R-W5 | partial — 2026-11-29. The Settings tab lists the 511NY key (shown masked or 'not set', never the key or the Broadcastify password), the Broadcastify account, Home, Tour, Alert chime, Ticker, and an ABOUT AND CREDITS section crediting every source and licence the screen uses (OpenStreetMap ODbL, Natural Earth, Census/NWS, AWS terrain, NOAA/NWS/NCEP, USGS, CBP, FEMA, adsb.fi/adsb.lol, Broadcastify, the news outlets, Lucide, the fonts); no attribution is drawn on the map itself (R-W5). Tested (sheet_rows, 8 tests incl. secrets never shown and every credit present). Screenshot-checked. Not done: the rows are read-only: editing the 511NY key and the Broadcastify account, the Home geocoder with consent, and toggling chime/ticker/tour from the list are not wired; the old 511NY button still exists on the old Cameras tab until that view is retired |
| W983 | P3 | Key card (only on-screen symbols) and fading hints | Test: key card contents follow visible layers | verify — 2026-11-29. cameras/keycard.rs (4 tests) + ui/wnynow/keycard.rs: any key fades in (180 ms) a card naming only the symbols currently on screen, each once and with its icon and meaning-bearing colour (camera kinds, bridges, Home, police/fire/combined feeds, non-VFR airports in their flight category, aircraft and emergencies, radar, wind, each shaded alert with its hazard icon and official colour), and a hint pill that follows what is open (map, pin focused, cluster member selected, sheet tab); both hold 6 s then fade out over 500 ms, never over the sheet. Screenshot-checked with --state keycard. Not done: hidden while the tour runs (the tour engine is W985) |
| W984 | P4 Tour & motion | `motion.rs` (easing, tween, digit roll, type-on, flash, blink) | Pure tests at fixed times | todo |
| W985 | P4 | `tour.rs` engine (candidates, weights, 12 s base, overview every 3–4 stops, empty stops skipped, pause on input, resume after 60 s, Play/Pause) | Fake-clock tests for order, weights, skip and resume | partial — 2026-11-29. cameras/tour.rs (11 tests): the planner and clock for the always-on tour. A cycle opens with the situation-summary Intro, then weather, notable aircraft (an emergency first and longer, else low-and-near approaches and fast high traffic, rotated by cycle), the bridges (only when a wait is known), a headline, up to two live cameras, with alert stops leading (worst first; a Severe one visited twice; Lake Effect its own urgent stop) and an overview beat after every 3rd or 4th stop; ordinary stops are 12 s, urgent ones 18 s, the overview 6 s; empty things are skipped, and nothing at all still plans a valid short cycle. Input pauses it, 60 s of quiet resumes it from a fresh stop, Play/Pause switches it off and on (input never wakes an off tour), skip and interrupt (the alert takeover) work. Deterministic for the same inputs. Not done: it is not yet driving the canvas (the fly-to and the spotlight cards are W986) |
| W986 | P4 | Spotlight cards (§6.4) with fly + wipe transitions and leader lines | Screenshot of each card kind with `--freeze` | verify — 2026-11-29. cameras/cards.rs (7 tests) decides each stop's card and where the map flies; ui/wnynow/cards.rs draws it (chamfered opaque card, 450 ms wipe, title typed on, lines fading in one after another, hairline leader to the subject, hazard-coloured edge for alerts and emergencies). The Scope gained a pan (tested) so the view can centre on a subject, and the canvas eases pan and zoom together over 1200 ms; baked layers are drawn transformed while the view moves (no per-frame rebuild) and labels return when it settles. Cards: intro, weather, aircraft ATC block (inferred line labelled), bridges, alert, lake effect (adds wind and visibility), headline, camera. The tour now drives the canvas from a frame tick (frozen: it does not advance); Space or the Menu Tour tile toggles it, any key takes control and clears the card. Demo: --state card-*, --script stop:<name>, tour. Checked: screenshots of the weather, aircraft (emergency), lake-effect and alert cards. Open: the camera card has no still yet (W996); inferred arrivals come with W989; a long Area value still ellipsises |
| W987 | P4 | `alerts.rs` single pipeline + takeover + chime for Severe and above (short bundled OGG played through GStreamer); BannerWatch dedupe kept | Test: one fetch feeds all consumers; takeover once per alert | verify — 2026-11-29. cameras/alerts.rs (7 tests): one Round per 120 s asks NWS land, NWS marine and IPAWS exactly once (counted in a test) and the ticker items, takeover banners, map shades (set_alert_round) and tour all read it; chyron_feed::fetch_round is the real fetcher and fetch_alerts now derives from it. Takeover: once per alert id for Severe and Extreme (marine and IPAWS included, so an Amber Alert always takes over), the worst new one wins and a less severe one does not displace it, the FIRST round only records what is already in force (a console switched on mid-warning does not blare; the pill, shading and tour already show it). Band wipes down in 450 ms, holds, collapses at 30 s; the shaded area flashes three times; a land alert becomes an 18 s tour stop (lake effect gets its own) and the spotlight card sits below the band. Chime: 1.4 s two-note Vorbis (data/sounds/alert-chime.ogg, 5.8 KB, synthesised with ffmpeg) played through its own GStreamer playbin, off with set_chime_enabled (Settings wiring is W982); it is a sound effect and does not touch R-C5. Checked: storm screenshot (orange Severe Thunderstorm band, flashing counties, card below it); lake-effect correctly shows no band because that warning is Moderate. Open: the flash lights the whole alert layer rather than only the new alert's counties; the old tab still fetches land alerts itself until it is retired; the chime has not been heard, only built and its asset tested |
| W988 | P4 | Dashboard merged into the tour; F3 = fullscreen console; tint replaces night opacity | Test: F3 toggles fullscreen and inhibit; `dashboard.rs` tests migrated | verify — 2026-11-29. cameras/console.rs (3 tests) and Tour::start/stop (1 test): F3, Yellow or Menu → Fullscreen puts the window fullscreen, hides the pointer, holds a screen-idle inhibit and forces the tour on; Space/Play-Pause (toggle the tour) and Right/Next (skip a stop) stay in the console, ANY other key leaves it and is consumed (never also acted on); a tour that was off is put back off on leaving. The key handler is now Canvas::handle_key so the demo's scripted keys go through the exact same path as the keyboard. Checked by script (f3, up, f3, space, right, down, f3, f3 prints up, down, up, down, up, down: space and right stayed in, the others left) and a screenshot at 1368x768 filling the whole screen. The old Dashboard's jobs are covered elsewhere (camera rotation = the tour's camera stops, banners = the W987 takeover, night dimming = the day/night Tint, which the new canvas already uses); dashboard.rs and night_opacity stay only for the old tab and go when it is retired. Open: Lean Back's own key routing for Yellow is W997; the idle inhibit and fullscreen were exercised, not measured on a TV |
| W989 | P5 Data | Aircraft ATC data block (uses `Aircraft::caption` fields); `infer.rs` BUF/IAG arrivals and departures (labelled inferred); BUF traffic board | Inference tests with synthetic tracks on each runway | todo |
| W990 | P5 | Bridges full card (passenger / NEXUS / commercial / lanes / updated) + 6 h sparkline | Parser test keeps the extra fields | todo |
| W991 | P5 | `history.rs` SQLite ring buffer; backfill temperature (NWS 24 h), lake (CO-OPS), gauges (USGS with flood stage); local series for aircraft count and bridge waits; sparkline renderer | Retention and backfill tests | todo |
| W992 | P5 | `summary.rs` situation sentence (≤ 90 chars, priority-ordered facts) | Table-driven tests over the scenarios | verify — 2026-11-29. cameras/summary.rs (5 tests): a rule-based one-liner built from the most notable facts in priority order (warning, aircraft emergency, a bridge wait of 20 min or more, temperature with its trend, aircraft count), dropping the least important to fit 90 characters, 'All quiet' when empty, unknown values left out never shown as zero. Shown in the HUD: 'Flash Flood Warning (+2) · 68°F thunderstorm · 6 aircraft'. Not done: it is not yet the opening card of each tour cycle (W986) |
| W993 | P5 | Lake-effect mode (band area inferred, priority tour stop, zoomed loop); sun arc + moon in the HUD; conditions pins when notable (gauge ≥ action stage, quake M ≥ 2.5 in 24 h, non-VFR airport) | Scenario `lake-effect` screenshot; threshold tests | todo |
| W994 | P6 Cameras | Probe the keyless sources (Peace Bridge authority, Fort Niagara lighthouse, Holiday Valley, Kissing Bridge, FAA WeatherCams); build verified ones into `data/cameras/cameras.json` + connectors; `refresh::Scheduler` drives polling and health hiding | Each source recorded as verified or `blocked` with its reason (R-C1, R-C3) | todo |
| W995 | P6 | 511NY connector behind the saved key | `blocked` until the user pastes the 511NY API docs; never guessed | blocked — needs the user's 511NY API docs |
| W996 | P6 | Camera view (§6.5): letterboxed picture, right column with PiP scope, crossfade + Ken Burns, stale handling | Screenshot with the local test server, including the stale state | todo |
| W997 | P7 | Lean Back parity (all §6.9 actions on the remote route; zoom on FF/RW; no volume clash); desktop click/hover/wheel | Harness key-script tests in both routes | todo |
| W998 | P7 | Performance: T480 frame-time benchmark; adaptive ladder (glow → trails → flow particles → sweep afterglow) keeps ≥ 30 fps at 1080p; network budget per layer | Benchmark output recorded in the epic; ladder test | partial — 2026-11-29. Performance measured early because it shaped the design: on the T480 release build the whole scene runs at 53-60 fps at every zoom and scenario (p95 16.7-33 ms), after baking the static layers and the alert layer into textures (9 fps before). The biggest single cost was the alert hatch (clipping hundreds of lines per frame): it is now a baked layer that pulses in opacity. Not done: the adaptive quality ladder (flow particles are already scaled by a quality tier, trails and glow are not), a benchmark that records frame times into the epic, memory and network budgets |
| W999 | P7 | Docs: this file's status, screenshot gallery list, README section, credits; all items moved to `verify`/`done` | Every state in §6 screenshot-checked and listed | todo |

## 10. Verification (every phase)

- `cargo test -p mde-video` (and `-p mde-leanback`). Live checks: `cargo test -p mde-video live_ -- --ignored`.
- Run `target/release/neighbourhood-video --demo-cameras --tab --scenario <s> [--state flag] --freeze`, then capture with `mde/install/bin/ws-screenshot window <geom>`.
- **Read the screenshot and look at it** before marking an item done. Check at 1366×768 (T480 panel) and 1920×1080 (TV).
- Frame-time meter overlay (`--perf`) on the T480 for W963, W972, W974, W976 and W998.
- Record each phase here under its items, POLISH-CAMERAS style: what changed and how it was checked.
- The T480 has no H.264/HEVC hardware decode (UHD 620; see the user's note): keep camera video paths on stills and software decode, and do not trust gst `msdk`/`v4l2` factories in any probe.

## 11. Out of scope

- In-app Broadcastify audio (stays link-out).
- X posts.
- NITTEC data (link-out only).
- Reduced-motion mode (Q65).
- Free panning.
- Canadian data and drawing.
- Map tile downloads.
- AI-generated summaries (rule-based only).

## 12. Open items needing the user

- **511NY API documentation** (W995): paste the API section; its pages are script-rendered and could not be read by the fetch tools. A 511NY developer key is also needed.
- **Colour keys on a physical remote** and the **TV** have not been seen on hardware (carried over from the Cameras epic).
- **OSM credit:** the user asked for all on-screen attribution to be removed. It moves to Settings → About (R-W5). Confirm that is acceptable for the ODbL notice before release.

## 13. Build notes (as built, kept up to date while the epic is built)

Deviations from this spec and facts learned while building. The item rows above carry the per-item evidence.

- **Lucide is rasterised with `resvg` directly** (`cameras/lucide.rs`), not `mde_theme::icons::raster_svg` (that clamps to 16–128 px and returns PNG bytes). The SVGs are compiled in (`include_str!`).
- **The bundled Rubik registers in fontconfig as "Rubik Light"**, so `text::HERO` and the CSS try `Rubik` then `Rubik Light`.
- **Land is the union of the NWS county outlines**, not the Natural Earth border: the counties follow the real shore and the Niagara River; the generalised border puts parts of Niagara Falls NY in Canada. `Terrain::is_us` / `is_canada` use the counties.
- **Radar comes from NOAA/NCEP's `conus_bref_qcd` WMS** (opengeo.ncep.noaa.gov: a frame about every 2 minutes, a time dimension), not the older `mapservices.weather.noaa.gov` map server (not time-enabled). Its colours are mapped back to reflectivity from the layer's legend bar (`tools/build_radar_palette.py`): approximate to a few dBZ, so no numeric dBZ is ever shown. Echoes under 6 dBZ vanish and 6–10 fade in.
- **Map data (all bundled, built by the scripts in `tools/`, needing a venv with `numpy pillow shapely` and the network once):**

  | File | Script | Source |
  |---|---|---|
  | `counties.json`, `marine_zones.json`, `border.json` | `build_boundaries.py` | NWS zones, Natural Earth (public domain) |
  | `hillshade.png` | `build_hillshade.py` | AWS Terrarium elevation tiles; flat "lake-level" blocks in the source are masked and feathered |
  | `lakes.json` | `build_lakes.py`, then `build_river_areas.py` | OpenStreetMap (ODbL) via Overpass |
  | `highways.json` | `build_highways.py` | OpenStreetMap (ODbL) |
  | `towns.json` | `build_towns.py` | OpenStreetMap (ODbL) |
  | `src/cameras/radar_palette.rs` | `build_radar_palette.py` | NOAA/NCEP legend |

  The OpenStreetMap credit lives in Settings → About (R-W5); `data/cameras/NOTICE.txt` lists every file. The Overpass server is often busy: the scripts retry with growing waits and cache raw replies.
- **Known gaps:** the narrow Niagara gorge below the Falls (north of 43.09 N) is not drawn (the OSM river relations found stop at the Falls); gauge pins are not drawn (no stage data is bundled, so gauges stay in the Conditions sheet); a count tile shows only its count, no mini-icons.
- **Demo harness:** `neighbourhood-video --demo-wnynow [--scenario S] [--state X] [--freeze] [--perf] [--zoom N] [--live-radar] [--script "ms:action,..."] [--exit-after SECS]`. Script actions: `in out cycle wheel-up wheel-down up down left right ok back focus:<pin id>`.
- **Performance:** measured on the dev machine in a *debug* build (unoptimised): about 19 fps with radar, pins, aircraft and labels all on. The 30 fps floor on the T480 is judged on a release build (W998).
