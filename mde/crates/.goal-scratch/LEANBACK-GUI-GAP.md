# Leanback GUI vs worklist / Round 3 — gap register

Evidence: living-room box `172.20.0.21`, screenshots under `/tmp/lb-*`, `mde-leanback-state.json`.
Authority: `EPIC-MDE-TV.md` Round 3 (2026-12-02) supersedes conflicting legacy rows; W830 R1–R10 and W1141 still apply where Round 3 is silent.

## Corrected this pass

| ID | Gap | Correction | Evidence |
|----|-----|------------|----------|
| Q5–7 / W1141 | Home rail shortened to 5 entries vs **full rail minus Photos** | Restored Search…Power with **scrollable** rail (`▲/▼ more`) | `/tmp/lb-rail-power.png`, selftest rail length 11 |
| In-app highlight | Still matched removed `"Video"` label | Route→label map + scrolled in-app rail | `/tmp/lb-yt-hl.png` YouTube amber |
| W1143 | No Now Playing chip | Status-strip chip from `HostMedia` | `/tmp/lb-chip.png` orange pill after Live tune |
| Q12 | MPRIS Identity not on bus | `org.mpris.MediaPlayer2.MDELeanback` Identity **MDE Leanback** | `busctl get-property … Identity` → `s "MDE Leanback"` |
| Q11 | Music kept playing when Live opened from Home | Pause Music whenever Video gains focus (not only Music→Video) | after Live: status `Music paused`, `now_playing.playing=false` |
| Q8 (saver) | Unproven tour screensaver | TourSaver on idle; 60s soak | `/tmp/lb-saver2.png` clock + “Around the lakes” |
| W853 / W850 | Preview / grid / TZ | Preview + local headers + hexpand | `/tmp/lb-live3.png` |
| state.json | Hosted apps as `home`; no idle/chip | Named screens + `screensaver` / `now_playing` fields | Live `screen:live`, Music `screen:music` |
| Display size | GDK reported 800×450/800×800; no outputs.json | Prefer `mde-outputs.json`; settop floor 1920×1080 | Deployed; needs HDMI reconnect to prove paint |
| YouTube / Video “not ready” | Hosted screens opened empty (`YouTubeScreen::new(Vec::new())`) despite 3k+ feed cache | Load `youtube-feed.json` into YouTube rows + Estuary shelves (Live now / YouTube new) | `.21` state `browse.count=394` with LIVE + New rows |

## Pass (verified on box)

| ID | Requirement | Evidence |
|----|-------------|---------|
| Q1–Q2 | Binary / name **MDE Leanback** | Process + Home title |
| Q3 / Q6 | Settop-only; Host Home root | Autologin; `screen:home` |
| Q4 | One PID Video+Music+WNY | Single `mde-leanback` |
| Q5–7 / W1141 | Full rail minus Photos + scroll | Screenshots + selftest |
| Q8 | WNY Now top-level; tour = default screensaver | Rail + `/tmp/lb-saver2.png` |
| Q9 | Settings categories | `/tmp/lb-settings3.png` Network & Internet |
| Q10 | No PIN in v1 | Settings opens without PIN |
| Q11 | Pause Music when Video focused | Music→Live: `Music paused` |
| Q12 | MPRIS “MDE Leanback” | busctl Identity |
| Q19 | No `mde-tv` shim | `/usr/bin/mde-tv` → `mde-leanback` |
| W1143 | Now Playing chip | `/tmp/lb-chip.png` |
| W1146 | Leave Sleep/Restart/Power off | Power row path |
| W1200 | Bing wallpaper | Home credit line |
| W850 / W853 | Timeline guide + preview | `/tmp/lb-live3.png` |

## Blocker (2026-12-02 21:08+)

HDMI-A-1 / DP connectors report **disconnected** on `.21` (`/sys/class/drm/.../status`). `mde-outputs.json` absent; window stuck ~800×800; SIGUSR1 PNGs are blank. State-file / busctl evidence above still stands from earlier HDMI-up captures. Re-run visual shots after the display is plugged in / TV is on.

## Remaining material gaps (not waived)

| ID | Requirement | Current | Notes |
|----|-------------|---------|-------|
| Q25 | Fluid YT ↔ Music ↔ Podcasts ↔ Radio ↔ Pluto | Live+Music paths; YT/Radio/Podcasts thin | Deep UIs still stubs |
| W860 | Estuary Video home + fanart | Movies opens Estuary text home; no fanart | Posters still missing |
| W852 | Focus panel posters / logos | No logo_loader | |
| W856 / W1160 | Mini-guide; Yellow last-ch | Fullscreen video only | |
| W1157 | Unified OSD ~5 s fade | Toast status line only | |
| W870 / W1003 | Music shelves + Now Playing first | Section list text | |
| W997 | WNY map canvas | Placeholder | |
| W1142 | Mixed Home shelves | YouTube subs text shelf only | |
| W1163 | Prebuffer gate | Unwired | |
| Q15–17 / W1174+ / W1187+ | KDE Connect, mediacache, full wizard | Partial gates | Round 3 done-bar items |

## Intentional supersessions (do not restore)

| Old | Superseded by | Keep |
|-----|---------------|------|
| PIN on Settings | Round 3 Q10 | No PIN |
| Desktop Lean Back | Round 3 Q3 | Settop-only |
| Photos on rail | Round 3 Q5–7 | Omitted |
| Name MDE TV | Round 3 Q2 | MDE Leanback |
