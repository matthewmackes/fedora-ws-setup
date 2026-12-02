# mde-tv: the MDE TV host

The one window of the set-top box (`mde-tv`, session `mde-settop`): Home (rail + shelves + wallpaper), Settings, and the
small screens around them. Video and Music still run as their own processes and are launched from here (`launch:`
effects, with deep links such as `--open-youtube <id>`). Design and history: `../EPIC-MDE-TV.md`; tasks: `../WORKLIST.md`.

Rule R5: every screen is a pure model (`leanback::Screen`) with a thin GTK view in `src/main.rs`; the models are what the
tests cover.

## Where things are

| Module | What |
|---|---|
| `tv.rs` | `Tv`: the navigator + every host flow (Settings, PIN, keyboard, Wi-Fi, fixed IP, setup checklist, safe mode, diagnostics, tester) |
| `home.rs` | Home screen: rail, Video shelf, first-boot entry |
| `settings_view.rs` | rows -> view, `privileged_args`, `NOT_CONNECTED_YET` (rows that say "Not available yet") |
| `netfacts.rs` `wifi.rs` `staticip.rs` `soundfacts.rs` `storagefacts.rs` `appfacts.rs` `diag.rs` | parsers for `nmcli`, `ip`, `df`, `wpctl`, `/proc`: pure, fixture-tested |
| `bing.rs` | the Home wallpaper (Bing image of the day, refreshed every 24 h, cached) |
| `pin_store.rs` `firstboot.rs` `safeflag.rs` `look.rs` `rowprefs.rs` | small per-user files under `~/.config/mde-leanback/` |
| `state.rs` | the state file (see below) |

## Files it uses

- `~/.config/mde-leanback/prefs.json` (shared prefs), `pin.json` (salted hash only, 0600), `setup-done` (first-boot marker), `keymap.json`
- `~/.cache/mde-leanback/wallpaper/bing.{jpg,json}`; `~/.cache/neighbourhood-video/youtube-feed.json` (read for the Home shelf)
- `~/.local/state/mde/tv-safe-mode` (written by mde-session after 3 crashes in 10 minutes; "Try starting normally" removes it)
- `$XDG_RUNTIME_DIR/mde-tv-state.json` and `mde-tv-screenshot.png` (see below)

## Observability (no camera needed)

`mde-tv` rewrites `$XDG_RUNTIME_DIR/mde-tv-state.json` whenever the screen changes: `screen` (home, settings, leave, pin, keyboard,
keytest, wifi, net-menu, net-keep, setup, diagnostics, safemode), `depth`, `focus`, `focused_label`, `rail`, `status`, the Settings
`category`/`row`/`rows`/`values`, the Home `shelf`, and `monitor`/`window` sizes. `kill -USR1 <pid>` saves a screenshot of the
window's own drawing (`mde-tv-screenshot.png`; the reason for a failure goes to `mde-tv-screenshot.err`). What the *compositor*
shows is different: check `mde-outputs.json` and `mde-windows.json` (`fullscreen`) in the same directory.

## Development switches (environment)

`mde-tv --windowed` (720p window instead of fullscreen), `MDE_TV_DEMO=settings|settings-system|power|keys:Down,Right,Ok,...`
(presses keys at start, for screenshots), `MDE_TV_FIRSTBOOT=1`, `MDE_TV_SAFEMODE=1`, `MDE_TV_EVDEV=1`, `MDE_TV_ALLOW_POWER=1`
(power and system changes only run in the set-top session or with this), `mde-tv --fetch-wallpaper`, `mde-tv --selftest`.
Use a temporary `XDG_CONFIG_HOME` / `XDG_CACHE_HOME` when taking screenshots so nothing real is changed. Unit tests never touch
the real PIN, prefs or feed files.

## End-to-end scripts (`../scripts/`, run as root on the test box)

`fake-remote.py` (a uinput remote), `e2e-box.py` (20+ checks: Home, Settings, prompts, launching Video), `soak-box.py` (random
keys, no OK). **Never press OK in a script without checking the focused label first** (a blind OK once ran Restart and Sleep on
the box), and press a harmless key first: after the screensaver the first key only wakes the screen. Redeploy a script after
editing it. Deploy loop: build release, `scp` the binary, install to `/usr/bin`, `systemctl reboot` (restarting greetd only gives
the fallback login; autologin runs at boot).
