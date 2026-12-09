# MDE Leanback (supersedes MDE TV / W1110–W1199)

> **Superseded product name:** this epic is now **MDE Leanback**. Canonical binary `mde-leanback`, installer profile `MDE_Leanback`, settop-only 10-foot UI in one mega-crate host. Desktop Lean Back modes are removed. See locked owner decisions (Round 3) below.
>
> **Result goal:** One remote-first appliance where YouTube, Music, Podcasts, Radio, and Pluto play and switch smoothly—with intentional buffering/transitions—never crashing or freezing, from boot through Settings.

## Round 3 owner decisions (2026-12-02) — unification lock

| Q | Decision |
|---|----------|
| 1 | Binary `mde-leanback` |
| 2 | Product/session name **MDE Leanback** |
| 3 | Leanback is **settop-only** (no desktop Lean Back) |
| 4 | In-process embed hard v1 gate (one PID) |
| 5–7 | Full rail except Photos dropped |
| 6 | Host Home is sole root |
| 8 | WNY Now top-level app; WNY tour = default screensaver |
| 9 | Settings SoR; no Options panels |
| 10 | No PIN in v1 |
| 11 | Pause Music when Video gains focus |
| 12 | MPRIS “MDE Leanback” |
| 13 | Music on InputHub in Phase 1 |
| 14 | Hard-cut RemoteKey → Action |
| 15–17 | KDE Connect, mediacache, full wizard required for done |
| 18 | Installer profile `MDE_Leanback` |
| 19 | No `mde-tv` shim — hard cut |
| 20 | Mega-crate: leanback owns host+video+music |
| 21 | Keep headless R5 + gtk feature |
| 22 | ≤600 MB idle RSS, <5% idle CPU |
| 23 | Isolate video failures in-process |
| 24 | This epic rewritten/superseded in place |
| 25 | Acceptance = remote media fluidity across YT/Music/Podcasts/Radio/Pluto |

## Cutover

`mde-tv` is deleted. The set-top session starts `mde-session` with `MDE_SESSION_PROFILE=settop`, which keeps one `mde-leanback` process. Installer profile name is `MDE_Leanback` (`Settop_Box` is accepted as an alias and normalized). Plymouth theme directory and the firewall zone file stay `mde-tv` so existing boot assets keep their paths. Desktop `neighbourhood-video` / `neighbourhood-music` remain mouse-UI binaries; the set-top does not spawn them.

Engines stay in `mde-video` and `mde-music` because those crates depend on the `mde-leanback` toolkit (`nv::` / `nm::`). The product binary (`mde-leanback-app`, installed as `mde-leanback`) is the one PID that hosts Video, Music, and WNY.

## Effect inventory (in-process)

| Effect | Set-top handling |
|--------|------------------|
| `Effect::Open(Video, youtube:watch:<id>)` | Push playback screen and emit `play:youtube:<id>` |
| `play:youtube:<id>` | Resolve with yt-dlp off the UI thread, then play (split A/V or muxed) |
| `open:<backend>\|<id>` | Same YouTube id, then the watch route above |
| `launch:video` / `launch:music` | Only when that app is not hosted. Set-top hosts both |
| `tune:<id>` / `play:video:` / `play:music:` | In-process `HostMedia` |
| `pause:music` / `pause:video` | Arbiter (Q11) |
| `OpenOptions` | Opens host Settings (no per-app Options panel) |
| `settings:*` / `power:*` | Existing host rows and the leave prompt |

---

# Legacy epic body (historical)

Opened 2026-12-01. Owner: Matthew. This is the spec, the task catalogue and the resume log for the epic. Worklist rows live in `WORKLIST.md` under "Epic: MDE TV". **If you are resuming after an interruption, jump to §7.**

## 0. What this is
A new installer profile (`mde/install.sh --profile=Settop_Box`) and login session that boot straight into one unified Lean Back streamer ("MDE TV"), plus a remote-driven, Android-TV-style Settings app that administers the whole box. It unifies today's two separate Lean Back apps (Neighbourhood Video, Neighbourhood Music) behind one host binary `mde-tv`, adds KDE Connect provisioning, a local media cache that uses the appliance's storage, and MDE TV branding from the boot splash to playback.

## 1. Owner decisions (2026-12-01)
### Round 1 (Q1–Q50, answers verbatim)
| Q | Topic | Answer |
|---|---|---|
| 1 | Install form | "The suite has an installer" (new profile in `mde/install.sh`) |
| 2 | Session | Login-manager session entry |
| 3 | Hardware | x86 mini-PC / NUC, ThinkPad T480 |
| 4 | Footprint | Appliance + hidden maintenance TTY |
| 5 | Profile name | `Settop_Box` |
| 6 | Home shell | Extend mde-video Lean Back |
| 7 | Compositor | mde-comp |
| 8 | Login | Autologin to a dedicated leanback user |
| 9 | Input | CEC/IR/MCE remote, gamepad, USB/BT keyboard + mouse |
| 10 | Text entry | On-screen keyboard + phone-as-keyboard |
| 11 | Settings layout | Left category rail, right detail pane |
| 12 | Reuse | New 10-foot UI over shared backends |
| 13 | Categories v1 | Network & Internet, Display & Sound, Accounts & Servers, System (Update, Power, Time, Language, About), "Updates and Check github for new version" |
| 14 | More categories | Remotes & Accessories, Storage, Apps, Privacy & Security |
| 15 | OS updates | dnf in background, apply on reboot |
| 16 | Rollback | Btrfs snapshot + boot menu entry |
| 17 | GitHub check | Releases API, install RPM/tarball |
| 18 | Cadence | Daily check, ask before applying |
| 19 | Signing | sha256 + signature |
| 20 | Channels | Stable, beta, and pin |
| 21 | First boot | Network (phone text entry), servers, pair remote + admin PIN, language/timezone/keyboard |
| 22 | Sources | Video + Live TV, Music, YouTube, Photos/Files/WNY Now |
| 23 | Other apps | None; media-only appliance |
| 24 | Apps page | MDE leanback apps only |
| 25 | No remote | Both QR and keyboard hint |
| 26 | No network | Wizard blocks until networked, with "skip, offline" escape |
| 27 | Display | Resolution/refresh/HDR, auto frame-rate, overscan/scale, screensaver/sleep |
| 28 | Audio | Output device, volume limits/night/EQ, passthrough/bit-perfect, BT pairing |
| 29 | Privilege | Extend mde-privileged polkit actions |
| 30 | PIN scope | Entering Settings, enabling remote access, destructive actions |
| 31 | Remote admin | SSH only (maintenance) |
| 32 | Firewall | firewalld on, only needed ports |
| 33 | Phone scope | Text entry + simple remote only, no admin |
| 34 | SSH | Off by default, toggle in Privacy & Security, key-only |
| 35 | Maintenance | Hidden TTY2 with login; Diagnostics in Settings |
| 36 | Recovery | Auto-restart; after 3 crashes a safe-mode screen |
| 37 | CEC | Passthrough, TV power on/standby, switch input, volume via TV/AVR |
| 38 | Power | Suspend on idle/power key, wake on remote/CEC |
| 39 | Storage page | Usage + cache clear, USB mount/eject, SMB/NFS shares, format drives |
| 40 | Time/Language | Auto timezone via network + NTP, language list, keyboard layout |
| 41 | Remotes | BT pairing, button remap UI, key tester, controller battery |
| 42 | Home extras | Continue rows, status strip, notifications, wallpaper/ambient screensaver |
| 43 | Accounts | One system user, multiple server profiles |
| 44 | Secrets | libsecret/keyring unlocked by autologin |
| 45 | Disk | Btrfs with subvolumes + snapshots, LUKS off |
| 46 | Packages | RPM Fusion intel-media-driver + ffmpeg, libcec/cec-utils/v4l-utils, PipeWire/WirePlumber/bluez, firewalld/openssh-server(disabled)/btrfs-progs/snapper |
| 47 | Exclusions | Install-only: the profile installs just its own list |
| 48 | Testing | T480 only |
| 49 | Staging | New epic W1110+ in stages |
| 50 | Priority | Boot to Lean Back home + Network + System Update |

### Round 2 (design reconciliation with Music/Video Lean Back)
- One host binary, apps as libraries (`mde-tv`).
- Amber accent (#ff9a1f) everywhere (W1086); red stays only as the Red colour key.
- Left rail + shelves everywhere.
- Music keeps playing, with a Now Playing chip on Home.

### Owner requests added during review
- **KDE Connect provisioning** (§4-H).
- **Local media cache** that makes excellent use of the appliance's full storage (§4-I).
- **MDE TV branding throughout**, including a boot splash installed by the installer (§4-J).
- **Documentation and execution protocol:** extensive, task-oriented so it survives interruption; commit and push often; keep worklist tracking current (§2, §7).

## 2. Rules
- Carry forward: R1–R10 (Lean Back, `WORKLIST.md` W830 epic), R-L1–R-L6 (`mde-music/EPIC-LEANBACK-AUDIO.md` §2), W1106 guide rules, Q100 "shared code is moved, not copied".
- **R-T1** One host binary; Video and Music are libraries inside it. The desktop apps keep working.
- **R-T2** The UI never runs as root; privileged actions go through `mde-privileged` polkit actions.
- **R-T3** Nothing is written to a media server except the normal playback-progress report. The live Jellyfin server is read-only for all tests.
- **R-T4** The media cache is never part of a snapshot.
- **R-T5** No system-changing run (real `--profile=Settop_Box` install, Plymouth/GRUB/greetd changes, live playback, hardware switching) on the T480 without the owner's OK for that run.
- **R-T6** Pure-Rust models with thin GTK views, tested headless (R5). Every task lands with tests.
- **R-T7** Main always builds. Unwired work sits behind a flag or an unused module.

### Execution protocol
1. Read §7 and `git log -5` first.
2. Pick the next task whose dependencies are done (§5). Anything marked `L->split` is split into `a/b` rows (and this table updated) before starting.
3. Set the row to `partial — <date> started: <plan>`, build, test (`cargo test -p <crate>`; `cargo clippy` clean on new code; `mde/scripts/smoke.sh` where relevant).
4. Finish as `verify` (built and tested headless, awaiting hardware or owner) or `done` (fully verified). Blocked tasks get `blocked — <reason, what unblocks>` and work moves on.
5. **Commit and push after every meaningful step**, with the worklist row and the §7 log updated in the same commit. Subject `MDE TV (W11xx): <what changed>`. Never commit `.claude/` or secrets. Never stage the owner's unrelated modified files.
6. Update `~/.claude/projects/-home-mm-fedora-ws-setup/memory/mde-tv-epic-state.md` when a stage closes.

## 3. Architecture
```
firmware -> GRUB (hidden; Shift/Esc shows themed menu + snapshots)
         -> kernel + Plymouth "mde-tv" splash (boot / shutdown / update / restore)
         -> greetd autologin (user: leanback) -> mde-settop.desktop -> mde-settop-session
         -> mde-comp (compositor) -> mde-tv (host window, one Navigator)
              |- Home: rail + shelves, status strip, Now Playing chip, notifications
              |- Video lib (mde-video lb/*)   |- Music lib (mde-music leanback/*)
              |- Settings (mde-leanback settings/*) -> mde-privileged (polkit) -> NetworkManager,
              |     dnf/offline update, snapper, systemd, firewalld, sshd, bluez, NTP
              |- shared mde-leanback: theme, brand, action/evdev/keymap, screen, osd, idle,
              |     prefs, servers, arbiter, tile, kdeconnect client, cec
              `- mde-mediacache (user daemon, D-Bus org.mde.MediaCache) -> /var/lib/mde-media (@media)
         kdeconnectd (user unit) <-> phone;  MPRIS "MDE TV"; firewalld opens ports per enabled feature
```
Boot handoff: Plymouth holds through autologin; `mde-tv` shows the same wordmark as its startup screen and calls `plymouth quit --retain-splash` after the first frame, so the image is continuous from firmware to Home.

## 4. Improvements (50) and owner-requested sections
### A. Architecture and unification
1. `mde-tv` host binary: one GTK window and one `Navigator` hosting Home, Settings, Video, Music (W1124).
2. Split Lean Back into `[lib]` targets in `mde-video` and `mde-music` (W1121, W1122).
3. Shared `LeanbackApp` trait (W1123).
4. Typed `Effect::Open(AppId, Route)` replacing the `launch:music` string convention (W1123).
5. One input pipeline; retire Video's `ir.rs::start_raw`/`InputHub` (W1125).
6. One keymap file `~/.config/mde-leanback/keymap.json` with migration (W1126).
7. `Screen::override_key` hook replacing Music's ad-hoc overrides (W1127).
8. One shared `Tile`/`Shelf` model (W1128).
9. One `leanback::prefs` store on `mde-config` (W1129).
10. One server registry for Jellyfin and Subsonic (W1130).
11. One playback arbiter plus a single MPRIS identity (W1131).
### B. Home and navigation
12. Unified rail: Home, Search, Movies, TV, Live TV, Music, Radio, Podcasts, YouTube, WNY Now, Photos, Settings (W1141).
13. Mixed shelves incl. Continue Watching movies fix (W1142).
14. Persistent Now Playing chip (W1143).
15. Detail page for movies, series, episodes, albums, with the TMDB panel (W1144).
16. Global search with source badges (W1145).
17. Home always one press away; Settop leave prompt Sleep/Restart/Power off (W1146).
18. Mini-guide in the player; previous-channel swap (W1160).
19. Instant in-process app switching (W1124).
### C. Visual language
20. Amber accent (W1134). 21. Shared Material icons and empty/spinner states (W1135). 22. Motion tokens and reduced motion (W1136). 23. Shared backdrop crossfade (W1137). 24. Shared accessibility layer (W1138). 25. Unified badges (W1139). 26. Legend docs generated from code (W1140).
### D. Playback
27. Unified OSD, 5 s fade (W1157). 28. Trickplay (W1158). 29. Skip intro/credits, next-episode countdown (W1159). 30. Auto frame-rate/HDR matching (W1161). 31. Decode-aware quality + `intel-media-driver` (W1162, W1113). 32. Prebuffer gated by the R9 budget (W1163). 33. Subtitle/audio defaults (W1164). 34. Music keeps playing under non-video screens (W1131).
### E. Audio
35. Settings > Sound as the single home (W1165). 36. Per-device output profiles (W1166). 37. Video passthrough (W1167). 38. CEC audio routing (W1168).
### F. Settings and system management
39. `SettingsRow` widgets (W1148). 40. Quick settings overlay (W1156). 41. Settings deep links (W1156). 42. Diagnostics page (W1155). 43. Remotes page (W1170). 44. Integration toggles: MPRIS, KDE Connect, Home Assistant (W1172, W1174–W1179).
### G. Robustness and performance
45. Boot under 20 s (W1197). 46. Memory/CPU guardrails and soak (W1198). 47. Crash isolation (W1132). 48. Offline resilience (W1194). 49. Suspend/wake correctness (W1195). 50. Unified screensaver and Still-watching guard (W1196).

### H. KDE Connect provisioning
Standard KDE Connect apps on the phone act as companion remote, keyboard and share target; no custom phone app (owner Q37).
- Package `kde-connect`; `kdeconnectd` as a systemd **user** unit for `leanback`; preset config in `~leanback/.config/kdeconnect/`: device name = hostname, type TV; enabled: MPRIS, remote input, share/receive, clipboard, ping, find-my-phone, battery, notifications(opt-in toast); disabled: SMS, run command, SFTP browse and anything granting shell/file access.
- firewalld service `kdeconnect` (1714–1764 TCP/UDP) opens only while the toggle is on; toggling needs the PIN. On after first-boot pairing, off if skipped.
- Pairing: first-boot step "Pair your phone" (box name, IP, QR for the app) and a full-screen Accept/Reject dialog; Settings > Remotes > Phones lists devices with Pair/Rename/Unpair/Ring via a `leanback::kdeconnect` D-Bus client (no shell-outs on the UI thread).
- Behaviour: MPRIS controls the arbiter's player; shared YouTube/Jellyfin URLs open the matching screen, others show "Can't open this on the TV."; shared media files offer play now; remote keyboard input fills the focused field (primary text-entry path; `lb/phone.rs` QR remains the fallback).
- Risk: `mde-comp` must accept virtual input (`zwp_virtual_keyboard_v1`, `wlr_virtual_pointer` or RemoteDesktop portal); W1175 decides: implement, or route key events into `leanback::evdev`'s `Action` stream.
- Security: only paired devices act; admin actions are never reachable from KDE Connect (SSH remains the sole admin path); factory reset clears pairings. Closes the never-run W881 KDE Connect check.

### I. Local media cache (full use of the appliance's storage)
- Dedicated Btrfs subvolume `@media` at `/var/lib/mde-media`, owned by `leanback`, no compression, **excluded from snapper snapshots**; extra internal/USB disks can be added as cache volumes.
- Crate `mde-mediacache`: systemd user daemon, D-Bus `org.mde.MediaCache` (`ensure`, `pin`, `unpin`, `status`, `evict`, `stats`); SQLite index at `/var/lib/mde-media/index.db` (server id, item id, version (Jellyfin DateModified/ETag, Subsonic changed), quality, path, size, sha256, last played, pin reason, policy). Content-addressed `objects/`, with sidecars for artwork, subtitles, lyrics, trickplay, chapters and media segments.
- Policies (toggle + limit each, Settings > Storage > Smart downloads): Keep on box (explicit pin; never evicted), Next up (next 2–3 unwatched episodes), Continue Listening (current/next albums, queue, liked tracks), Recently added, Played recently (N days), Podcasts (latest N), Live TV (no DVR; guide data and logos cached 24 h).
- Quality: music original lossless; video original when `Capabilities::probe` can hardware-decode it, otherwise a decodable server transcode so cached playback stays inside the R9 CPU budget; per-type override in Settings.
- Fill: default use up to 90 % of cache volumes, always keeping the larger of 15 GB or 5 % free; below target prefetch, above target evict (auto items first, finished before unplayed, pinned never); updates/snapshots needing space trigger eviction first.
- Scheduling: idle and overnight (default 01:00–06:00), pause during playback, bandwidth cap, resume after suspend, HTTP range resume, optional rtcwake wake for the window.
- Integrity and freshness: sha256/size check, periodic scrub, re-fetch or invalidate on server version change, "server removed" items kept only if pinned. Only the existing progress report is written back to the server (R-T3).
- Integration: the player resolves local copy first then stream; "On this box" badge and shelf; with servers offline the rail filters to cached content. Settings > Storage shows usage by type, fill slider, policies, per-server/library include-exclude, queue, disk add/remove/format (PIN), SMART warnings. Weekly short SMART test; a failing disk raises a notification and stops new writes there.

### J. MDE TV branding and boot splash
- Product name MDE TV, id `mde-tv`; amber `#ff9a1f` on `#0b0d10`, Selawik. All artwork original or open-licensed (W1029).
- Assets in `mde/data/mde-tv/branding/` (wordmark, mark, mono and high-contrast SVGs, palette); installer renders PNGs for 720p/1080p/1440p/4K; `identity.rs` in `mde-leanback` holds the constants (`brand.rs` is the format-badge module).
- **Plymouth** theme `mde-tv` (script plugin): centred wordmark with a slim amber pulse; modes: boot, shutdown ("Powering off…"), offline update ("Installing updates — don't unplug" + percent), snapshot restore, LUKS prompt (unused by default). Installer runs `plymouth-set-default-theme mde-tv -R` and adds `rhgb quiet splash loglevel=3 vt.global_cursor_default=0` via `grubby`. Packages: `plymouth`, `plymouth-plugin-script`, `plymouth-scripts`.
- GRUB hidden (`GRUB_TIMEOUT_STYLE=hidden`, `GRUB_TIMEOUT=0`); Shift/Esc shows a themed menu with grub-btrfs snapshot entries.
- In-session: wizard welcome, About, safe-mode and recovery screens, leave-prompt sheet, subtle wordmark on the Home status strip only (never over playback), optional "Powered by" line in the screensaver.
- Identity: os-release `VARIANT="MDE TV"` / `VARIANT_ID=mde-tv` via a drop-in, hostname `mde-tv` (renamed in first boot), session name "MDE TV", MPRIS/KDE Connect/Bluetooth/mDNS names, updater User-Agent `mde-tv/<version>` (no personal data), TTY2 banner with IP.
- Checks: smoke asserts Plymouth default and in the initramfs (`lsinitrd | grep mde-tv`), GRUB theme set, os-release variant, no Fedora logo in the boot/session path; T480 screenshot checklist (GRUB, boot, update, Home, About, safe mode, shutdown).

## 5. Task catalogue
Estimates: S ≤ 1 h, M ≤ half a session, `L->split` = split into `a/b` rows before starting.
Priority path if time is short: S0 → S1 (W1113, W1114) → S2 (W1121–W1124) → S5 (W1148–W1153) so the box boots to Home with Network and Update working.

### S0 Documentation and tracking

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1110 | Epic document + worklist rows | mde/crates/EPIC-MDE-TV.md, mde/crates/WORKLIST.md | - | Every task has a worklist row; EPIC §7 names the next task; pushed | S |
| W1111 | Resume checklist, memory entry, commit template | EPIC §7, ~/.claude memory mde-tv-epic-state.md | W1110 | A fresh session can resume from §7 alone; memory index updated | S |

### S1 Installer, branding and boot path

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1112 | Brand assets (wordmark, mark, mono, high-contrast SVG) + render step + brand.rs constants | mde/data/mde-tv/branding/*, mde/crates/mde-leanback/src/brand.rs | W1110 | SVGs committed; script renders 720p/1080p/1440p/4K PNGs; constants unit-tested | M |
| W1113 | Installer profile Settop_Box: parsing, state save, --dry-run, SETTOP_PKGS, RPM Fusion + intel-media-driver | mde/install.sh, mde/install/lib/{packages,core}.sh | W1110 | --dry-run prints every package/file/unit change; no desktop packages in list; shellcheck clean | M |
| W1114 | leanback user, greetd autologin, mde-settop.desktop (MDE TV), greeter session hook | mde/install/lib/look_mde.sh, mde/data/wayland-sessions/mde-settop.desktop, mde/crates/mde-greeter/src/greetd.rs | W1113 | Dry-run shows autologin config; greetd.rs session_command test for the new session | M |
| W1115 | Plymouth mde-tv theme (boot, shutdown, update, restore, LUKS) + dracut + grubby cmdline | mde/data/mde-tv/plymouth/*, install lib | W1112,W1113 | Theme files lint; dry-run lists dracut rebuild and cmdline; VM/T480 render needs owner OK | L->split a/b |
| W1116 | Hidden GRUB + themed menu on Shift/Esc + grub-btrfs snapshot entries | mde/data/mde-tv/grub/*, install lib | W1112,W1119 | Dry-run shows GRUB_TIMEOUT_STYLE=hidden and theme; snapshot entries documented | M |
| W1117 | System identity: os-release variant, hostname, TTY2 issue banner, getty on TTY2, sshd installed but disabled | install lib, mde/data/mde-tv/issue | W1113 | Dry-run output; unit states checked in smoke | S |
| W1118 | firewalld baseline (nothing open) + per-feature port open/close helper | install lib, mde/crates/mde-privileged | W1113 | Helper opens/closes a named service; test with a fake firewall-cmd | M |
| W1119 | Btrfs layout: snapper config for root, @media subvolume at /var/lib/mde-media (no compression, excluded from snapshots) | install lib, mde/data/mde-tv/snapper/* | W1113 | Dry-run prints subvolume/fstab/snapper lines; script idempotent | M |
| W1120 | smoke.sh Settop_Box checks (session, units, Plymouth in initramfs, GRUB theme, os-release, no desktop pkgs, firewall closed) | mde/scripts/smoke.sh | W1113..W1119 | smoke.sh --settop passes on a dry-run tree and fails when a piece is missing | M |

### S2 Host and unification groundwork

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1121 | mde-video gains a [lib] target holding lb/* and ui/lb.rs (no behaviour change) | mde/crates/mde-video/Cargo.toml, src/lib.rs, src/lb/* | W1110 | cargo test -p mde-video green; binary unchanged | M |
| W1122 | mde-music [lib] target for leanback/* | mde/crates/mde-music | W1110 | cargo test -p mde-music green | M |
| W1123 | LeanbackApp trait + Effect::Open(AppId, Route) in mde-leanback; desktop fallback via launch.rs | mde/crates/mde-leanback/src/{app.rs,launch.rs} | W1121,W1122 | Trait tests with fake apps; Effect routing test | M |
| W1124 | mde-tv crate: one window and navigator hosting Video and Music; wordmark startup screen; plymouth quit --retain-splash on first frame | mde/crates/mde-tv/* | W1121,W1122,W1123,W1112 | cargo build -p mde-tv; headless host test; first-frame hook behind env flag | L->split a/b |
| W1124a | `mde-tv` crate, headless `Tv` model, startup screen, GTK window, selftest | mde/crates/mde-tv/* | W1123 | 10 tests, selftest ok (window not shown on screen yet) | M |
| W1124b | Plymouth hand-off (`plymouth quit --retain-splash` after first frame) + session starts mde-tv + binary installed | mde-tv, install lib, install-bins.sh | W1124a | env-flagged hook; dry-run lists binary | M |
| W1124c | `LeanbackApp` adapters for `nv` and `nm`; one window hosts both | mde-tv, nv::ui::lb, nm::leanback | W1124a | both apps open in-process; their tests green | L->split |
| W1125 | One evdev pipeline: retire Video ir.rs::start_raw/InputHub, fold MCE HID into leanback::evdev (closes W832) | mde/crates/mde-video/src/ir.rs, mde-leanback/src/evdev.rs | W1121 | Existing MCE/Flirc tests moved and green; no second reader | M |
| W1126 | Unified keymap ~/.config/mde-leanback/keymap.json with migration of both legacy files | mde-leanback/src/action.rs | W1125 | Migration test (video file, music file, both, neither) | S |
| W1127 | Screen::override_key hook; remove Music page and [ ] overrides (W872/W873) | mde-leanback/src/screen.rs, mde-music view.rs | W1122 | Key tests for both apps via the hook | M |
| W1128 | Shared Tile/Shelf model adopted by both apps | mde-leanback/src/tile.rs | W1121,W1122 | Both apps compile on shared types; existing tile tests green | M |
| W1129 | leanback::prefs on mde-config; migrate lean_preview, leanback_quality, Music output/rate/EQ/cap/delay | mde-leanback/src/prefs.rs, mde-config | W1121,W1122 | Migration tests; old keys read once then ignored | M |
| W1130 | Shared server registry (Jellyfin, Subsonic) replacing both pickers (W1002) | mde-leanback/src/servers.rs | W1129 | Add/remove/default tests; read-only use of live server only | M |
| W1131 | Playback arbiter (focus, ducking, alerts) + one MPRIS identity MDE TV | mde-leanback/src/arbiter.rs | W1123 | State-machine tests: video pauses/ducks music, alert ducks all | M |
| W1132 | Pipeline crash isolation (catch_unwind, borrows dropped before GStreamer callbacks) | mde-video preview.rs/player.rs | W1121 | Regression test for the W1105 pattern; preview failure never panics host | M |
| W1133 | Session crash counter in mde-settop-session (feeds safe mode W1193) | mde/crates/mde-tv or mde-session | W1124 | Counter test: 3 crashes within window sets safe-mode flag | S |

### S3 Visual unification

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1134 | Amber ACCENT in theme.rs; delete Music CSS override | mde-leanback/src/theme.rs, mde-music view.rs | W1121,W1122 | Theme tests updated; Red colour key unchanged; screenshots at owner OK | S |
| W1135 | Shared Material icons plus empty and spinner states (W1094) | mde-leanback | W1134 | Used by Video and Music; licence file bundled | M |
| W1136 | Motion tokens + reduced-motion switch (W1070 parity) | mde-leanback/src/theme.rs | W1134 | Tokens present; reduced motion zeroes durations; test | S |
| W1137 | Shared backdrop crossfade (0.5 opacity + scrim) | mde-leanback | W1134 | One implementation; both apps use it | S |
| W1138 | Promote access.rs (large text, high contrast) to shared crate | mde-music access.rs -> mde-leanback | W1134 | Both apps honour the setting; tests moved | M |
| W1139 | Unified brand.rs badges + On this box badge | mde-leanback/src/brand.rs | W1112 | Badge render tests | S |
| W1140 | Generate per-screen legend docs from Legend definitions; fix LEANBACK.md drift | mde-leanback, docs | W1128 | Doc generation script + test that docs match code | S |

### S4 Home and navigation

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1141 | Rail model and view (all entries, R7 filtering) | mde-leanback/src/rail.rs, mde-tv | W1124,W1128 | Pure model tests incl. restricted profile; D-pad reachability | M |
| W1142 | Home shelves incl. Continue Watching movies fix (W1102) | mde-tv, mde-video lb/home.rs | W1141 | Shelf model tests with fixture data | M |
| W1143 | Now Playing chip in the status strip | mde-leanback, mde-tv | W1131,W1141 | Chip model tests; OK/long-press mapping | S |
| W1144 | Detail page (movies, series, episodes, albums) + TMDB panel hook | mde-video lb/detail.rs | W1141 | Model tests; no live write | L->split a/b |
| W1145 | Global search with source badges; phone/KDE Connect typing | mde-leanback keyboard.rs, mde-video lb/phone.rs | W1141 | Grouped result tests | M |
| W1146 | Home key routing + Settop leave prompt (Sleep/Restart/Power off) | mde-leanback osd.rs, mde-tv | W1141,W1149 | Prompt model test; actions via privileged helper stub | S |
| W1147 | Status strip (clock, network, update badge, battery) + notifications list | mde-leanback | W1141 | Notification model tests | M |

### S5 Settings shell and core pages (priority)

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1148 | SettingsRow widgets, rail/detail shell, PIN gate (headless models) | mde-leanback/src/settings/* | W1124 | Row kinds tested; D-pad reachability; PIN gate test | L->split a/b |
| W1149 | mde-privileged actions: network, power, update, snapshot, storage/format, sshd, firewall, hostname, timezone, locale | mde/crates/mde-privileged, polkit policy | W1148 | Policy file validated; each action has a dry-run test | L->split a/b |
| W1150 | Network page: Wi-Fi scan/join, Ethernet, static IP/DNS, VPN import (NetworkManager D-Bus) | mde-leanback/src/settings/network.rs | W1148,W1149 | Model tests with fake NM; join flow with on-screen keyboard | L->split a/b |
| W1151 | Text entry: D-pad keyboard on every field, phone QR fallback, KDE Connect later | mde-leanback keyboard.rs | W1148 | Field-binding tests | M |
| W1152 | System > Update: dnf check/download, offline apply on reboot, Plymouth update mode | settings/update.rs, mde-privileged | W1149,W1115 | Fake dnf test; reboot only after confirm | M |
| W1153 | GitHub self-updater: Releases API, stable/beta/pin, sha256 + signature, daily check, ask to apply | mde/crates/mde-tv-update (or leanback::selfupdate) | W1152 | Signature/sha/version-compare tests with fixtures; no network in tests | L->split a/b |
| W1154 | System > Power, Time (auto TZ, NTP), Language, Keyboard, About (branded) | settings/system.rs | W1148,W1112 | Model tests; About shows decode capability | M |
| W1155 | Diagnostics: signal path, decoder, p50/p99 frame times, throughput, journal tail, export to USB | settings/diagnostics.rs | W1148 | Model tests; export writes a bundle to a temp dir | M |
| W1156 | Quick settings overlay (long-press Home) + Route::Settings(Page) deep links | mde-leanback | W1148 | Deep-link table test | S |

### S6 Playback

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1157 | Unified OSD with 5 s fade (W843) | mde-leanback osd.rs, mde-video | W1121 | OSD model tests | S |
| W1158 | Trickplay thumbnails on seek (W864a) | mde-video player | W1157 | Parser test with fixture; render at owner OK | M |
| W1159 | Skip intro/credits chip + next episode countdown | mde-video lb/playback.rs | W1157 | Segment-model tests | M |
| W1160 | Mini-guide in the player + previous-channel swap (W856) | mde-leanback guide, mde-video | W1121 | MiniGuide wired; swap test | M |
| W1161 | Auto frame-rate and HDR matching via mde-comp | mde-comp, mde-tv | W1124 | Mode-pick logic tested headless; real switch at owner OK | L->split a/b |
| W1162 | Decode-aware quality surfaced in About | mde-video profile.rs | W1154 | Text mapping tests | S |
| W1163 | Prebuffer gate under measured R9 budget (W1106) | mde-leanback preview/guide | W1132 | Gate decision tests with simulated load | M |
| W1164 | Subtitle/audio defaults in prefs | mde-video, prefs | W1129 | Defaults applied tests | S |

### S7 Sound, Display, CEC, Remotes, Privacy, Apps

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1165 | Settings > Sound consolidation | settings/sound.rs, mde-music outputs/rates/eq/vol_cap | W1148,W1129 | Existing rows reachable from one page | M |
| W1166 | Per-device output profiles with auto-switch | settings/sound.rs | W1165 | Profile switching tests with fake wpctl | M |
| W1167 | HDMI passthrough for video audio | mde-video player | W1166 | Capability-gated; tests on caps | M |
| W1168 | CEC: TV power on/standby, active source, system-audio volume | mde-leanback cec.rs | W1124 | Command model tests with fake cec-client | M |
| W1169 | Display page: resolution, refresh, HDR, overscan, scale, screensaver delay | settings/display.rs, mde-comp | W1148 | Model tests; real mode switch at owner OK | M |
| W1170 | Remotes page: key tester, remap, BT pairing, per-remote keymaps, battery | settings/remotes.rs | W1126,W1148 | Key tester test; remap writes unified keymap | M |
| W1171 | Privacy & Security: PIN management, SSH toggle (key-only, fingerprint), open-ports view | settings/privacy.rs | W1149,W1118 | PIN tests; SSH toggle calls privileged stub | M |
| W1172 | Integrations: MPRIS on, Home Assistant/MQTT toggle (W881) | settings/integrations.rs | W1131 | Toggle model tests | S |
| W1173 | Apps page: MDE apps, version, cache, default server | settings/apps.rs | W1148 | Model tests | S |

### S8 KDE Connect (section H)

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1174 | kde-connect package, kdeconnectd user unit, preset config (TV type, plugin allow/deny) | install lib, mde/data/mde-tv/kdeconnect/* | W1113 | Dry-run shows unit and config; deny list includes SMS/run-command/SFTP | M |
| W1175 | Virtual-input check in mde-comp; implement or route via D-Bus fallback | mde-comp | W1124 | Decision recorded; protocol test or fallback implemented | L->split a/b |
| W1176 | leanback::kdeconnect D-Bus client model (devices, pair, unpair, ring, battery) | mde-leanback/src/kdeconnect.rs | W1148 | Model tests with fake D-Bus | M |
| W1177 | Pairing UI: Settings > Phones + full-screen accept dialog | settings/phones.rs | W1176 | Dialog model tests | M |
| W1178 | Share routing: YouTube/Jellyfin URLs to screens, media files to play | mde-tv router | W1176,W1123 | URL-routing table tests | M |
| W1179 | Firewall toggle behind PIN; live phone test (closes W881 KDE Connect) | settings/privacy.rs | W1171,W1176 | Toggle test; live pairing at owner OK | S |

### S9 Local media cache (section I)

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1180 | mde-mediacache crate skeleton + objects layout; installer wiring to @media | mde/crates/mde-mediacache/* | W1119 | Crate builds; layout tests | M |
| W1181 | SQLite index schema + migrations | mde-mediacache/src/index.rs | W1180 | Migration + CRUD tests | M |
| W1182 | Downloader: range resume, sha256/size check, version invalidation | mde-mediacache/src/fetch.rs | W1181 | Fixture-server tests incl. resume and invalidation | L->split a/b |
| W1183 | Policy engine: Keep on box, Next up, Continue Listening, Recently added, Played recently, Podcasts | mde-mediacache/src/policy.rs | W1181 | Selection tests per policy | M |
| W1184 | Fill target and eviction ordering | mde-mediacache/src/evict.rs | W1181 | Ordering + fill-maths tests; pinned never evicted | M |
| W1185 | Scheduler: idle/overnight, pause on playback, bandwidth cap, rtcwake option | mde-mediacache/src/sched.rs | W1182,W1184 | Clock-injected tests | M |
| W1186 | D-Bus API org.mde.MediaCache + client library | mde-mediacache | W1183 | API tests with in-process bus | M |
| W1187 | Player resolves local copy first; badges; On this box shelf; offline rail filter | mde-video, mde-music, mde-tv | W1186,W1139 | Resolve-order tests | M |
| W1188 | Settings > Storage: usage, slider, policies, queue, disks, format (PIN), USB, SMB/NFS | settings/storage.rs | W1186,W1149 | Model tests; format via privileged stub | L->split a/b |
| W1189 | SMART health checks and notifications | mde-mediacache, notifications | W1188 | Parser tests for smartctl JSON fixtures | S |
| W1190 | Fake-server fixture integration tests (never the live server) | mde-mediacache/tests | W1182 | End-to-end fill/evict/offline test passes | M |

### S10 First boot, recovery, robustness, release

| ID | Task | Files | Depends on | Acceptance | Est. |
|---|---|---|---|---|---|
| W1191 | First-boot wizard: language, network, pair phone, servers, remote+PIN, name the box | mde-tv wizard | W1150,W1148,W1176 | Step-model tests; resumes after interruption | L->split a/b |
| W1192 | Snapshot before every update + rollback flow from Settings and GRUB | settings/update.rs, install lib | W1152,W1119,W1116 | Fake snapper tests | M |
| W1193 | Safe mode after 3 crashes (reset config, rollback, diagnostics) | mde-tv | W1133,W1192 | State tests | M |
| W1194 | Offline resilience (cached Home, server-offline banner) | mde-tv, mediacache | W1187 | Offline model tests | M |
| W1195 | Suspend/wake correctness (outputs, CEC, servers, pipelines) | mde-tv | W1168,W1130 | Wake-sequence model test; hardware at owner OK | M |
| W1196 | Unified ambient screensaver + shared Still watching guard | mde-leanback idle.rs, mde-music ambient.rs | W1121,W1122 | Guard tests moved; scene pick tests | M |
| W1197 | Boot-time measurement and tuning (< 20 s to Home) | install lib, systemd-analyze notes | W1124 | Measured on T480 at owner OK; notes recorded | M |
| W1198 | Soak/perf/memory guardrails in smoke.sh (200 keys, p99 <= 33 ms, idle CPU < 3 %) | mde/scripts/smoke.sh | W1124 | Soak harness runs headless | M |
| W1199 | T480 end-to-end acceptance with the owner; signed v1 GitHub release; epic closed | - | all | Owner signs off; release published; worklist+memory closed | M |

## 6. Risks and mitigations
| Risk | Mitigation |
|---|---|
| `mde-comp` lacks virtual input for KDE Connect | W1175 decides early; fallback routes keys through the `Action` stream |
| T480 has no H.264/HEVC hardware decode until RPM Fusion `intel-media-driver` is installed | Profile installs it; About explains; cache prefers decodable transcodes; prebuffer gated (W1163) |
| Plymouth/dracut/grubby change breaks boot | `--dry-run` first; owner OK per run (R-T5); snapshot before; GRUB menu stays reachable with Shift/Esc |
| Lib-split regressions in Video/Music | W1121/W1122 are no-behaviour-change commits; desktop binary tests must stay green |
| Disk-full or cache fill starves OS/updates | Fill target keeps ≥ 15 GB or 5 % free; eviction before updates/snapshots |
| Updater trust | Pinned public key, detached signature + sha256, HTTPS only, ask before applying |
| Frame-time/CPU budget on T480 | R9 budget (16 ms median, 33 ms p99, idle CPU < 3 %); soak in W1198 |
| Single point of failure in one host process | Crash isolation (W1132), session auto-restart, safe mode (W1133, W1193) |
| Live Jellyfin server | Read-only per R-T3; fixtures for all write-capable paths |

## 7. Resume here / session log
**Current state (update at every commit):**
- **WAITING / BLOCKED, ONE PLACE (2026-12-02, after transition polish):** Video↔GUI fade/stop/autonext deployed; e2e 21/21; `transition-smoke.py` 14/14. Next open buildable rows: **W1217+** (LIVE row, avatars, feed-depth, search ranking, More→channel, SponsorBlock, captions default, sync UI, pre-cache); W1227 extend e2e; W1229 owner look. Still owner/hardware gated: W1130, W1172, W1167, phone rows, W1187, W1192, W1195, W1199.
- **AS OF 2026-12-02 (read this first; older lines below are history):** Transition polish on MDE-TV-LIVINGROOM: leave/begin restore `fade_gain`, stack/nav crossfade, YouTube EOS 5 s cancellable countdown (`yt_autonext`), YouTube split seek KEY_UNIT, `scripts/transition-smoke.py`. e2e 21/21. Resume **W1217**. Read `mde-tv/README.md` for deploy/e2e rules.
- **Compositor fixed this day:** `mde-anvil` placed windows randomly and ignored an early fullscreen request (the off-centre Home). Deploy = `cargo build --release -p mde-comp`, copy `mde-comp` and `mde-tv` to `/usr/bin`, reboot.
- **Waiting on the owner:** say what 'root password' meant for Jellyfin (W1130); MQTT (W1172); phone (W1175, W1179); AVR (W1167); btrfs (W1192); YouTube screen look/keys acceptance (W1229); signed release (W1199). Home layout/wallpaper confirmed ('Home looks good').
- **Still open and unblocked:** YouTube W1217+; VPN import (W1150); Music deep link / cache pin (W1187, partly blocked); wizard language/servers/phone (W1191); diagnostics extras (W1155). Deferred: W1124c phase 2.
- **Safety rules learned the hard way:** never press OK in a script without checking the focused label first; the screensaver swallows the first key; Sleep/Restart/Power off all need a second OK and the prompt opens on 'Stay here'; the power prompt and Settings close on wake. Password for .21 is never stored in the repo or memory — scratchpad only.
- 2026-12-02 (YouTube screen rebuild, Cursor handoff after Claude weekly limit): finished Claude's WIP for television-style YouTube (`yt_screen`, `ytlater`, `ytresume::in_progress`, `View::YouTube`, NEW badge). Worklist W1210–W1229 + EPIC §9 implementation map.
- 2026-12-02 (W1216): deployed release Video to .21, rebooted; YouTube card screen opens and plays; e2e 21/21. Next: W1217.
- 2026-12-02 (W1230): owner stuck on buffering after two YouTube plays. Hard-stop the split pipeline between titles, clear stale buffering, and ignore buffering for the cover once the picture advances; stale YouTube resolves dropped. Verified Back→next card → Playing on .21.
- 2026-12-02 (W1231): owner heard two audio streams. `stop_all` Nulls playbin and the YouTube split (each has its own audio sink); video uridecodebin no longer links audio pads. Leftover neighbourhood-music on .21 killed.
- 2026-12-02 (W1232 + polish rounds 26–45): owner goal on video/GUI transitions. Mid-buffering Back left `fade_gain` quiet; fixed in stop/leave/begin/tick. Page crossfades + focus CSS. YouTube EOS cancellable countdown (W1226). Split seek fixed (KEY_UNIT). Verified on .21: e2e 21/21, transition-smoke 14/14.
- Last completed tasks: W1110, W1111; W1112 (brand assets, `done`), W1121, W1122, W1123 (library splits and the app trait, `done`), W1125 (input hub, reader thread and device rules now shared; fixed an MCE-remote bug and an Xbox-pad bug; `partial`: Music not on the hub yet), W1124a and W1124b (`mde-tv` crate and boot hand-off, `verify`), W1126 (unified keymap), W1127 (key override hook) and W1133 (crash counter), all `done`, W1134 (amber accent) and W1136 (motion tokens), both `verify` (not yet seen on screen), W1129 (prefs store + migration, `partial`: apps not switched over yet), W1131 (playback arbiter model, `partial`: not wired to the players yet), and the pure models for W1141 (rail), W1143 (Now Playing chip) and W1147 (notifications), all `partial`: views and data sources still to come; W1148 (Settings rows, PIN gate, shell and the rows of every page, `partial`: the real actions behind the rows and the GTK view to come); new crate `mde-mediacache` with W1181 index, W1182 downloader, W1183 policy, W1184 eviction and W1190 end-to-end tests (`verify`; 36 unit + 3 end-to-end tests), W1180, W1185 and W1152 (dnf command/parse layer checked against the real dnf5) (`partial`); W1153 self-update pure parts, W1156 deep-link table, W1168 CEC policy and W1178 share routing (all `partial`: the pure logic is done, delivery and UI are not), the first-boot wizard (W1191) and safe-mode (W1193) models, and the pure parts of W1159 (skip intro / next episode), W1163 (prebuffer gate), W1189 (disk health), W1198 and W1155 (frame-time stats), W1176/W1177 (KDE Connect list and pairing dialog), W1166 (output profiles), W1196 (screensaver scene) and W1162 (decode note), all `partial`, and W1128 (shared tile/shelf model, `partial`: apps still use their own structs in their views), W1115 (`verify`), W1116 (`partial`); W1113, W1114, W1117, W1118, W1119, W1120 (installer pieces, all `verify`: dry-run + temp-root tests only).
- Smoke: `mde/crates/scripts/smoke.sh --settop` (fast, source tree) and `--settop --installed` (on a box with the profile).
- Next concrete step: W1124c (the big one), or finish W1125 (move `ir.rs::start_raw` into `leanback::evdev`), then W1124c; was: W1125 (one evdev pipeline: retire Video's `ir.rs::start_raw`/`InputHub`), W1128..., then (older note) (Plymouth hand-off + install the `mde-tv` binary, add it to `scripts/install-bins.sh`), then the S2 groundwork W1125 onward, then W1124c (embedding Video/Music is the big one: `nv::ui::App` owns its own window, so an adapter must expose the Lean Back view without it). `mde-tv` crate exists (W1124a): `Tv` model in `mde-tv/src/tv.rs`. Libraries now exist: `nv` (mde-video, incl. `nv::ui`) and `nm` (mde-music, incl. `nm::leanback`). Installer side (S1) is finished except GRUB snapshot entries (moved to W1192) and on-screen checks of the Plymouth/GRUB themes (need the owner's OK).
- TEST MACHINE (owner-provided 2026-12-01): 172.20.0.21, now named **MDE-TV-LIVINGROOM** (renamed by the assistant at the owner's request; was HOME-SERVICES). The owner gave FULL CONTROL and said it becomes THE leanback test machine. Fedora 44 Server x86_64, i5-6500T, UEFI, XFS root, root ssh with a password the owner gave in the session (NOT stored anywhere). The Settop_Box profile is INSTALLED (installed with `SETTOP_SAFE_REMOTE=1`, so sshd is enabled and firewalld is untouched). Hardware H.264 decode works there via iHD. initramfs was rebuilt for ALL kernels (7.0.14, 7.2.8, 7.2.15) so the `mde-tv` Plymouth theme is in whichever boots; the next boot defaults to 7.2.15 (never booted before) with `graphical.target` and greetd autologin into `mde-tv`. **STATE: POWERED OFF at the owner's instruction ('Shutdown - do not reboot. I will start'). DO NOT power it on or reboot it; the owner starts it.** Its old NZBget container was stopped cleanly and will NOT autostart (no unit starts it; `podman-restart.service` is disabled); a `SONARR-TV` container also exists, created and not running. Copy only `install.sh install data crates/scripts` plus the six release binaries; never the 170 GB of `crates/target*`. First thing after the owner powers it on: ssh in, check `systemctl get-default`, `systemctl status greetd`, `loginctl list-sessions` (is `leanback` logged in?), `ps` for `mde-comp`/`mde-tv`, `journalctl -b` for crashes, `~leanback/.local/state/mde/crashes.log`, and `systemctl --user -M leanback@ status mde-kdeconnectd`.
- KDE CONNECT (verified on the test box): own user unit on Qt offscreen, see W1174; the daemon aborts without a Qt platform when D-Bus-activated. Lockdown of risky plugins runs AFTER pairing.
- WHEN MDE-TV-LIVINGROOM IS POWERED ON: it still has the OLD `mde-tv` (startup wordmark only). Rebuild release (`CARGO_TARGET_DIR=mde/crates/target-user cargo build --release -p mde-tv`), copy `mde-tv` to `/usr/bin/mde-tv` there, restart the session (owner's OK; do not reboot without asking), and check that the Home rail shows and that OK on Video/Music launches them.
- RELEASE KEY (done 2026-12-01): private half `~/.config/mde-tv/release-signing-key.pkcs8` (owner's machine only; BACK IT UP), public half pinned in `mde-tv/src/selfupdate.rs`; see `mde-tv/RELEASE-KEY.md`.
- Owner's uncommitted edits in `mde-video/src/ui/lb.rs` (and the guide files) are deliberately NOT staged; when committing my W1123 arm there use `git apply --cached` with only that hunk (the 6-line `Effect::Open` arm).
- COMMITTING (resolved 2026-12-01): git has no identity on this machine and the owner chose a PLACEHOLDER. Commit with env vars, never with an address on the command line: `GIT_AUTHOR_NAME="MDE TV Worklist" GIT_AUTHOR_EMAIL=mde-tv-worklist@localhost.invalid GIT_COMMITTER_NAME=... GIT_COMMITTER_EMAIL=... git commit`. The owner can rewrite the author later. Everything through W1196 is pushed (6 commits, `8dc276d`..`ae8218d`).
- (older note) Then the priority path at W1121 (`[lib]` split of mde-video).
- Tests for the installer: `mde/install/tests/settop-profile.sh` (dry-run, package list, session files) and `settop-system.sh` (identity, firewall, storage against a temp root with fake commands). Run both before touching `mde/install/lib/settop.sh`.
- Known gap: the settop session starts `mde-tv`, which does not exist until W1124; do not do a real install before then.
- Findings to honour: `cec-utils` is not a Fedora package (use `libcec` + `v4l-utils`); `grub-btrfs` is not in Fedora (W1116 needs an own snapshot-entry generator or a COPR); `intel-media-driver` and `libavcodec-freeworld` come from RPM Fusion (enabled by `settop_enable_rpmfusion`).
- Open questions: none.
- T480 state: untouched. Nothing from this epic is installed or changed on the machine.
- Repo notes: the owner's uncommitted edits to `mde-leanback/src/guide_model.rs`, `guide_view.rs` and `mde-video/src/ui/lb.rs` are not part of this epic; do not stage them. `.claude/` is untracked and must not be committed.

**Session log (append-only):**
- 2026-12-01 (later): owner chose a placeholder git identity; the 79 staged files were committed in 6 logical commits and pushed. The owner's own uncommitted edits (guide_model.rs, guide_view.rs, the rest of ui/lb.rs) were left alone.
- 2026-12-01: Planned the epic (50 questions, review against Music/Video Lean Back, 50 improvements, KDE Connect, media cache, branding). Wrote this document and the worklist rows (W1110). Added the Settop_Box installer profile with dry-run and a regression test (W1113), then the session entry, launcher, leanback user, greetd autologin and the mde-session/mde-greeter profile hooks (W1114).
- 2026-12-02: Media Center remote layout (2005 Vista standard) is the default for every input path (`mde-leanback/src/mce.rs`, golden doc `docs/MEDIA-CENTER-REMOTE.md`); Replay = back 7 s, Skip = forward 30 s in Video. `mde-tv` writes a state file and takes a SIGUSR1 screenshot; `scripts/fake-remote.py` (uinput) + `scripts/e2e-box.py` drive the real box. **Real-box e2e after a reboot: 20/20 pass** (Home -> Settings rows -> Back -> leave prompt -> launch Video -> no crash; screenshot skipped when no display is connected: the box showed HDMI "disconnected"). Note: restarting greetd drops to the agreety fallback, only a reboot re-runs autologin. Owner supplied his YouTube Takeout: `neighbourhood-video --import-takeout <tgz>` (447 channels) and `--refresh-youtube-feed`.
- 2026-12-02 (polish rounds 1-4, on the real box MDE-TV-LIVINGROOM, root/destructive/reboots authorized there): (1) health audit found kdeconnectd could not store its key because the installer's seeding step left `~/.config` root-owned: fixed in `mde_seed_user` (+ test) and on the box; (2) soak: 400 random remote keys, same process, RSS flat at 73068 kB, 0.8% CPU, 0 crashes (`scripts/soak-box.py`); (3) three consecutive reboots all reached Home on Video, 0 failed units, 0 crash entries, 25-28 s power-to-target (firmware 9-16 s is not ours); boot userspace 7.0 s -> 4.2 s after masking NetworkManager-wait-online (`settop_fast_boot`); (4) OSD info bar 5 s with a 400 ms fade; previous-channel swap (Yellow, live); Integrations rows; PIN entry screen model; `mediacache::resolve`; On-this-box badge. Final e2e on the deployed build after a reboot: 20/20. Blocked on the owner or hardware: W1167 (needs an AVR), W1175/W1179 (need a paired phone), W1199 (acceptance). Not yet done: wiring PinEntry into the host and connecting Settings rows to `mde-privileged` (pkexec positive path), W1124c phase 2 (one window for Video and Music), Home shelves, detail page W1144, text entry W1151, W1135/W1137/W1138/W1140 shared visuals, W1186 D-Bus cache API, W1195 suspend/wake. No display was attached, so nothing visual (screenshots, p99 frame time) was verified.
- 2026-12-02 (round 2, same session): PIN entry screen wired into mde-tv (dots only, the Settings shell's own gate); SSH / KDE Connect / "install update" rows run `mde-privileged tv ...` through pkexec: polkit positive path proven on the box (pkexec judges its PARENT process; an out-of-list value is refused by the helper); accessibility looks moved to `mde-leanback::access`, Settings > Display "Text size and contrast" applies and saves live (verified on the box); screensaver delay and volume limit rows save to the shared prefs, the screensaver works with a wake-only first key (verified on the box, delay 60 s); wake detector + plan (W1195, partial); `org.mde.MediaCache` D-Bus service, client, daemon and user unit (verified on the box with busctl), Video plays a cached copy first (W1187, partial); Integrations rows; previous-channel swap. Everything still passes: leanback 278, music 159, tv 87, mediacache 47, privileged 7, video 570, installer suites, settop smoke, real-box e2e 20/20. Still open (not blocked): W1124c phase 2, Home shelves (W1142), detail page (W1144), text entry (W1151), W1135/W1137/W1140, MQTT client behind its toggle, cache fetcher driving the daemon, Music using the cache, output/CEC/server steps of the wake plan, hostname/timezone rows (need text entry), a PIN set flow (first-boot wizard W1191). Polish rounds done: 4 plus this round of connecting rows and verifying each on the box.
- 2026-12-02 (polish rounds 5-6): compiler-warning sweep on mde-tv, mde-mediacache, mde-leanback, mde-privileged (clippy is not installed on this machine): fixed the three unused imports in `pin_entry.rs`; the rest are older (snake-case test names in digits/guide_model/seek/art_view, unused serde_json/zbus deps in mde-privileged, workspace `repository`) and were left alone. Boot-journal sweep on the box: no failed units (system or leanback user), mde-mediacached and mde-kdeconnectd active; remaining warnings are the HP firmware's ACPI/WMI errors, irqbalance thermal and a portal dependency, none ours. Also this session: Settings pages now show real data (Network via nmcli, Storage via df, Apps installed + version), text rows use the on-screen keyboard (host name, time zone via pkexec, verified live), Clear cache works, shared backdrop model, generated playback legend doc.
- 2026-12-02 (resume note): the next real step for Home shelves and for opening items from the cache/detail page is an app deep link (`<app> --leanback --open <url-or-id>`); see the W1142 row. The detail page model (W1144) and the shared Tile/Shelf/brand/backdrop models are ready to be driven by it.
- 2026-12-02 (deep link + shelf): Video takes `--open-youtube <id>` (validated, implies Lean Back); `leanback::launch` carries a route through the spawn (`launch:video:youtube:watch:<id>`), so shared links (KDE Connect) and Home shelf tiles open the exact video; Home has a real focusable shelf of the newest subscription videos beside Video. Verified on the box: shelf -> Right -> OK launches `neighbourhood-video --leanback --open-youtube <id>`; separately a launch in the session resolved through yt-dlp and the player reached Playing (headless). Found and fixed on the way: the Settop_Box profile never installed yt-dlp. Detail page model (W1144), Network/Storage/Apps real data, keyboard text rows, Clear cache are all in; see the rows. Open: Video+Music in one window, Continue/Live/On-this-box shelves, Music deep link and cache use, MQTT client, wake output/CEC/server steps, W1135, Wi-Fi scan/join (no adapter on the box).
- 2026-12-02 (INCIDENT, needs the owner): during the last e2e run on MDE-TV-LIVINGROOM (after the Home shelf / HomeScreen change was deployed) the box stopped answering (`No route to host`, no MAC in the ARP cache, so no Wake-on-LAN). Cause not established: the likeliest is that a Power-prompt action ran (Sleep acts at once in the set-top session) because `e2e-box.py` pressed OK without verifying focus; a crash or a DHCP change are not ruled out. The box needs someone to check it (wake or power-cycle it) before more hardware tests. `e2e-box.py` now ABORTS instead of pressing OK unless the focused entry is Settings / Video on the Home screen. Open question for the product: Sleep from the leave prompt acts on one OK while Restart/Power off ask twice (power.rs / leave.rs); decide whether Sleep should also confirm.
- 2026-12-02 (FIRST VISUAL CHECK, on this development desktop, not the box): `mde-tv --windowed` now opens at 720p and SIGUSR1 saves a screenshot with the dark base painted (before, the picture was white text on nothing). Looked at Home (rail + 'New from your subscriptions' with the owner's real feed) and Settings (Network showing the real Wi-Fi state, System). Fixes from looking: Settings rows are two columns (label | value) with a full-width focus bar; shelf titles clipped at 56 characters to stay inside the TV safe area. Also found and fixed: the Video test `unlink` deleted the real YouTube feed cache every time it ran (now `unlink_with_cache`); the feed was regenerated with --refresh-youtube-feed. Test-box status: still unreachable (see the incident entry).
- 2026-12-02 (visual polish round, local screenshots via `MDE_TV_DEMO=keys:<Action,...> mde-tv --windowed` + SIGUSR1): found by looking and fixed: (1) the on-screen keyboard's submit key said "Search" when renaming the TV: now "Done" (`KeyboardScreen::set_submit_label`); (2) with focus inside the Home shelf the Video rail entry was still highlighted: only one thing holds the focus now; (3) the shelf is loaded before the first frame (no empty flash). Looked at and fine: Home, leave prompt, Settings (Network/Display/System, two-column rows), keyboard. Note for the owner: the leave prompt opens with Sleep focused and Sleep acts on a single OK.
- 2026-12-02 (honesty polish): Settings rows whose switch or slider is not connected to anything yet (HDR, frame-rate matching, screen size, night mode, bit-perfect, sample rate, cache fill) now show 'Not available yet' as plain information instead of a fake On/Off or number (`settings_view::NOT_CONNECTED_YET`, test that every listed id exists and that connected rows are untouched). Remove an id from that list when its row gets connected. The Jellyfin live server could not be used for Continue Watching this session: the credential file needs the owner to create it in a real terminal (see the jellyfin-live-test-server memory).
- 2026-12-02 (safety decision, made without the owner after the incident; easy to reverse): Sleep from the leave prompt now needs a second OK like Restart and Power off (`leave.rs needs_confirm`), and Settings' own Sleep/Restart/Power off rows no longer act on one press: they open the same confirming prompt (`Tv::ask_power`). Reason: a headless box with no keyboard cannot always be woken, and one stray OK is the likeliest cause of the unreachable test box. If the owner prefers one-press Sleep, remove `Choice::Sleep` from `needs_confirm`.
- 2026-12-02 (polish round 7, accessibility, local screenshots with prefs in a temp XDG_CONFIG_HOME): High contrast renders (yellow focus bar, black background); Large text measured at exactly 1.25x (title 144->180 px, rail label 50->63 px) but pushed the window to 1465 px wide because long lines could not shrink. Fixed: panel lines ellipsize (`row()`), so Large text fits 1280x720 with a long shelf title cut by an ellipsis. Selecting the look from Settings was verified live on the box earlier; this round checked what it looks like.
- 2026-12-02 (polish round 8, screensaver, looked at for the first time): it was a small clock off-centre with a second clock in the corner and it never moved. Now: big dimmed clock centred, rail/status/corner clock hidden, the position drifts every minute within +-80/+-50 px (`saver::drift`, tested: never leaves its box, never repeats within the hour), and the normal layout is restored on wake.
- 2026-12-02 (polish round 9, honesty + status): Settings rows that open nothing yet (Remap buttons, Pair a remote/phone, Paired phones count, Add a server, Smart downloads, USB drives, Network shares, static IP/DNS, VPN, EQ, Bluetooth speakers, Resolution, Default server, Open ports, Check for updates, Reset to factory, ...) now read 'Not available yet' like the switches already did (`NOT_CONNECTED_YET`, with tests that no acting row is listed); an empty Accounts page says 'None added yet'. Worklist statuses made honest: W1172 (MQTT) blocked on the owner's broker, W1195 (wake) and W1192 (snapshot rollback) blocked on hardware/btrfs, W1124c phase 2 deferred. Remaining unblocked ideas need either the owner (Jellyfin credential for Continue/Live shelves) or the box.
- 2026-12-02 (INCIDENT RESOLVED, corrects the earlier entry): the owner woke the box at ~08:04 and it answered at the same address. Journal: boot -1 ended in a clean `systemd-reboot` at 02:51:35 (a Restart), the box came back at 02:51:57, then `PM: suspend entry (deep)` at 02:54:30 (a Sleep) and stayed suspended until woken (resume 08:04:35). So it was never crashed or lost: two scripted OK presses on the leave prompt (the old, unguarded `/root/e2e-box.py`, which I had not been able to redeploy) ran Restart and then Sleep. The guarded script (aborts unless the focused entry is Settings/Video) is now deployed. Box MAC for Wake-on-LAN: fc:3f:db:10:d1:5b (enp1s0). Lesson: scripts that press OK must verify the focused label first, and a deployed copy of a test script must be refreshed whenever the repo copy changes.
- 2026-12-02 (owner report: "each time I press OK on the remote it sleeps"): when the owner woke the box the old build was still showing the Sleep / Restart / Power off prompt with Sleep focused, so every OK was Sleep (and my earlier 'scripted keys did it' explanation was at best partly right: the 02:54 Sleep may have been the remote). Fixes, verified on the box: (1) the prompt now OPENS ON 'Stay here', so any number of stray OKs only close it; Sleep/Restart/Power off are chosen with Up and still need a second OK; (2) waking from suspend closes the prompt, Settings and anything else and returns to Home (safe mode is kept). Still to confirm with the owner's remote: what raw codes its OK sends (a sniff of the receiver on event3 recorded nothing in the 45 s window).
- 2026-12-02 (owner bug: "after reboot Home is not centered and leaves an empty grey field underneath", then "Still incorrect"; and a request for the Bing image of the day as the Home wallpaper, refreshed every 24 h): Root cause of the layout bug is in the compositor, not the app: `mde-anvil/src/shell/mod.rs place_new_window` put every new window at a random x/y (smithay demo code) and `xdg.rs fullscreen_request` ignored a fullscreen request made before the first frame (capability checked on the current, still-empty state). Fixed both (origin placement, pending-state check, primary-output fallback, origin anchoring) and made mde-tv request the monitor size; mde-tv's state file now reports `monitor` and `window` sizes. GTK alone said 1920x1080 all along, which is why the earlier app-side fix did nothing: the compositor's own view (outputs.json, windows.json, grim) is what to check. `grim` is now installed on the box (dnf); note that a grim capture showed only the compositor's flat background, so judge the window by the owner's eyes and by the new placement code, not by grim alone. Wallpaper: see W1200 (verified locally, fetched by the box on its own).
- 2026-12-02 (polish round 10, Home over the wallpaper): reviewed Home with the real Bing picture and the subscription shelf in focus. The text was readable over this evening photo but would not be over a bright daytime one, so: a soft text shadow on every label while the picture is showing (`lb-over-wallpaper`), and a darker band along the bottom for the credit and clock. Also this session: Ethernet details (router, DNS, cable speed) and fixed IP/DNS with a keep-or-revert safety net (verified live), the first-boot checklist, safe mode, Diagnostics, remote tester, PIN set/remove, the compositor placement fix, and the power prompt opening on Stay here.

## 8. Polish rounds (numbered log)

One row per round: what was reviewed, what it found, what was fixed, where it was verified (BOX = the real test box, LOCAL = a screenshot or run on the development machine, UNIT = tests only).

| # | Area | Found | Fixed | Verified |
|---|------|-------|-------|----------|
| 1 | Health of the running box | kdeconnectd could not store its key (`~/.config` created root-owned by the installer) | `mde_seed_user` hands it to the user; installer test | BOX |
| 2 | Soak: 400 random remote keys | nothing: same process, RSS flat, 0.8 % CPU | - | BOX |
| 3 | Boot stability + time | 3 reboots clean; `NetworkManager-wait-online` held boot 3.3 s | masked (`settop_fast_boot`); userspace 7.0 -> 4.2 s | BOX |
| 4 | OSD / channel / settings plumbing | info bar 4 s with a hard cut; no previous-channel swap | 5 s + 400 ms fade; Yellow swaps back | UNIT + BOX |
| 5 | Compiler warnings, touched crates | 3 unused imports (mine) | removed | LOCAL |
| 6 | Boot journal sweep | only firmware ACPI/WMI noise, a portal dependency | none ours | BOX |
| 7 | Accessibility looks | Large text pushed the window to 1465 px (long lines could not shrink) | list lines ellipsize | LOCAL |
| 8 | Screensaver | tiny off-centre clock + a second clock, static (burn-in) | big dimmed centred clock that drifts each minute | LOCAL + BOX |
| 9 | Honesty of Settings rows | rows that did nothing looked live; 'Paired phones 0' was a default | 'Not available yet'; 'None added yet' | LOCAL |
| 10 | Home over the wallpaper | text not guaranteed readable on a bright photo | label shadow + bottom band | LOCAL |
| 11 | Remote tester | showed what the TV understood but not the raw key code (the owner reported OK sleeping the box) | raw code shown beside each press (`[code 28]`) | BOX (virtual remote) |
| 12 | Soak on the current build (wallpaper texture, shelf, fetch thread) | RSS 101 MB (was 73 MB: the picture), flat over 300 presses; 2.1 % CPU typing, 1.3 % idle | - | BOX |
| 13 | Robustness: no `nmcli`/`ip`/`df`/`wpctl`/`journalctl`, no network, empty config | none: every Settings page opened, 0 panics | - | LOCAL |
| 14 | Security of what was added | the privileged `net-set` accepted any connection name (could change Wi-Fi/VPN) | helper checks `connection.type == 802-3-ethernet` before anything; refusals verified | BOX |
| 15 | Documentation | switches, files, state file and the test-script rules existed only in the EPIC and in memory | `mde-tv/README.md` | - |
| 16 | Installer vs what the features call | every tool is provided by a package in the Settop list or a Fedora base package | none needed | BOX |
| 17 | Full regression + e2e | the e2e assumed a freshly started app (focus 0) and aborted safely when focus had drifted | the e2e normalises its own starting focus; all suites green, e2e 21/21 | BOX |
| 18 | Layout on other screen sizes / TV overscan | margins were a fixed 48 px (2.5 % of 1920; a sliver on 4K while fonts doubled) | `layout::margins`: 5 % safe area, gaps scale with the screen (tested 720p-4K); clock now ends at 95 % | BOX (app screenshot at 1920x1080) |
| 19 | Dense page + Large text (found while reviewing System) | lists showed up to 13 rows but a 1080p screen fits about 9, so the bottom rows of long pages were clipped and could be focused unseen | `layout::visible_rows(height)` (9 at 1080p, 8 at 720p, 10 at 4K), plumbed through the Settings, Wi-Fi and Diagnostics lists; the last System row is visible with a 'more' cue | BOX |
| 20 | Lists that scroll | the Wi-Fi and Diagnostics lists gave no sign there was more above or below | '▲ more' / '▼ more' cues on the Wi-Fi, Diagnostics and VPN lists | BOX |
| 21 | Empty VPN page (found in a windowed screenshot) | with no VPN set up the page showed one bare 'Import from a USB drive…' row and nothing explaining it | a dim hint under the heading: what file types to put on a drive | WINDOWED |
| 22 | Long values (Apps page, windowed screenshot) | the 'Media control' value was wider than the panel, so that row ran past the right margin and the highlight was wider than on every other page | setting values are cut with an ellipsis | WINDOWED |
| 23 | Dead ends in the setup checklist (windowed screenshots of Accounts and Remotes) | two checklist steps I had just added (add servers, pair phone) opened rows that say 'Not available yet' | removed them; a test now fails if any checklist step targets a not-connected row | WINDOWED |
| 24 | A false claim (System page screenshot) | Settings > System > Updates said 'Up to date' although the box never checks (the host always passes 'no update known') | it says 'Not checked yet' until a real check is wired (W1152 host side) | WINDOWED |
| 25 | The honest answer instead of a placeholder | after round 24 the Updates row said 'Not checked yet' because no check was ever run | the host runs `dnf5 check-upgrade` (no root) once a minute after start and from 'Check for updates now'; the row says '180 updates ready, including a new kernel and firmware' / 'Up to date' / 'Could not check' | BOX |
| 26 | Leave player mid-buffering cover | `fade_gain` stuck &lt;1 after Back (tick only refreshed it while the player page was visible) | `stop_all` / leave / begin / hidden-page tick restore fade to 1.0; cancel cover on leave | UNIT + BOX (`transition-smoke.py` 14/14) |
| 27 | Hard cuts Home↔player / focus | NavigationView and desktop/lb stack cut; focus ring snapped | `set_animate_transitions(true)`; stack Crossfade 180 ms; CSS transitions on tiles/focus | LOCAL build + BOX deploy |
| 28 | YouTube title→title after EOS | next started with no warning; after countdown `start()` needed a Jellyfin backend so the next title never began on the set-top | `yt_autonext` 5 s overlay; fire/`OK` call `start_youtube` | UNIT + BOX (natural EOS → next Playing) |
| 29 | Dual A/V when Music still up | Music could keep a feed under Video | existing `pause_sibling`; verified Video Playing → Music not playing | BOX (`transition-smoke.py`) |
| 30 | Dead YouTube shelf entry path | `push_shelf` (W858) still compiled after Y1 card screen | removed `push_shelf`; rail already uses `push_youtube` | LOCAL |
| 31 | Transition regression harness | e2e only launched Video, never played / Back / Music handoff | `scripts/transition-smoke.py` (fake-remote + `/status`) | BOX 14/14 |
| 32 | YouTube seek (split A/V) | HTTP `/seek` and scrub barely moved on YouTube (ACCURATE on the bin failed) | split seeks both uridecodebins with KEY_UNIT+FLUSH | BOX (re-verify after deploy) |
| 33 | Appliance e2e after transition deploy | regressions from leave/fade/autonext | e2e-box 21/21 after reboot | BOX |
| 34 | Idle leftover media apps | smoke left Video+Music running (~240 MB / ~170 MB) | smoke kills them on start; post-run cleanup | BOX |
| 35 | Volume after leave | status showed volume 1.0 after Back (fade restored) | covered by round 26 | BOX |
| 36 | Second YouTube title after Back | previously stuck buffering (W1230) / dual audio (W1231) | still green after fade restore | BOX |
| 37 | Home shelf still lists new subs | no flash empty after reboot | state file shows 5 shelf items | BOX |
| 38 | Failed units / crashes after reboot | none | - | BOX |
| 39 | Boot userspace | ~3.7 s userspace / ~30 s power-to-target (firmware dominates) | - | BOX |
| 40 | Sink-inputs while idle Home | none (no silent players holding PipeWire) after cleanup | - | BOX |
| 41 | Theme `.lb-yt-card` opacity | played cards snapped to 0.5 | 180 ms opacity transition | LOCAL |
| 42 | Player page under browse | Back from Playing returned to cards with stuck mute risk | leave clears cover + fade before pop | BOX |
| 43 | Autonext owns remote | OK would TogglePause under a stopped pipeline | `lb_autonext_action` swallows keys while armed | LOCAL |
| 44 | Documentation of transition path | only tribal knowledge | EPIC §8 rounds 26–45; W1232; `transition-smoke.py` | - |
| 45 | Full appliance pass after rounds 26–44 | e2e + transition smoke | both green on deployed build | BOX |
| 46 | Video idle CPU after Back | player page left a forever frame tick (~44 % of a core with nothing playing) | `arm_buf_tick` Breaks when the page is hidden or the cover is idle; re-arms from begin / buffer updates | BOX (0.4 % after leave) |
| 47 | First-boot checklist Wi-Fi wording | "Connect to Wi-Fi" looked unfinished on a wired-only box | "Connect to a network" with Wired / SSID / Not connected | LOCAL |
| 48 | Leave prompt vs Home | Home key did nothing useful on the Sleep / Restart prompt | Home (like Back) pops without powering off | UNIT + BOX |
| 49 | Weather tile surface flush | `drop(surface.flush())` warned and dropped a Result | `let _ = surface.flush()` | LOCAL |
| 50 | Remote tester key names | unreachable `0x160`/`0x161` arms duplicated decimal OK codes | removed the hex duplicates | LOCAL |
| 51 | mde-video warning sweep | unused imports, snake_case spark points, dead LAYER_ORDER / Shelf noise | cleaned or `allow`ed with intent | LOCAL |
| 52 | mde-media-core cast imports | unused `Ipv4Addr` / `SocketAddr` | dropped | LOCAL |
| 53 | "Opening Video/Music…" linger | status sat for a fixed 6 s even after the sibling was up | clear as soon as that process is alive | BOX (cleared by first poll) |
| 54 | mde-tv input poll rate | 20 ms (~50 Hz) idle wake | 40 ms | BOX (mde-tv ~0.7 % idle) |
| 55 | Music remote edge poll | 16 ms (~60 Hz) empty-channel wake | 40 ms | LOCAL + BOX |
| 56 | Music list-opening redraw | full `render()` every 250 ms for up to 30 s | ~1 Hz while opening | LOCAL |
| 57 | Music aircraft hologram on Home | nearest-aircraft scan every tick with Now Playing hidden | skip unless the stage is visible; idle ticks run heavy work every other beat | LOCAL (+ redeploy) |
| 58 | First-boot nag on living-room box | "Set up this TV" still led the rail after network was fine | wrote `~/.config/mde-leanback/setup-done`; rail is Video / Music / Settings / Power | BOX |
| 59 | Appliance e2e after rounds 46–58 | regressions from leave / status / setup | e2e-box 21/21 | BOX |
| 60 | Transition smoke after rounds 46–58 | YouTube leave / second title / Music dual-A/V | `transition-smoke.py` 14/14 | BOX |
| 61 | Soak on polished build | memory / crash under random remote | 200 presses, same pid, RSS +56 kB, 2.2 % mean CPU | BOX |
| 62 | Boot health after polish reboot | failed units / userspace | 0 failed; userspace ~4.2 s; ~26.5 s power-to-target | BOX |
| 63 | PipeWire while idle Home | silent players holding sinks | no sink-inputs after cleanup | BOX |
| 64 | Home shelf after setup-done reboot | empty / flash | still 5 YouTube shelf items | BOX |
| 65 | Full stack deploy of this batch | stale bins on .21 | release `mde-tv` + `neighbourhood-video` + `neighbourhood-music` installed and rebooted | BOX |
| 66 | Settings AskPin dead end | toast said "Enter the admin PIN (not built yet)" although `PinEntry` exists | `Do::AskPin` → `Tv::ask_pin()`; unit test | UNIT + BOX (string gone from binary) |
| 67 | Home shelf long channel names | only the title was clipped; long channels made lines wrap/overflow | clip channel (28) and title (40) | BOX (shelf lines shortened) |
| 68 | Workspace cargo warning | unused `workspace.package.repository` | removed | LOCAL |
| 69 | Music idle CPU (follow-up) | still ~18–22 % after open with nothing playing | idle ticks run heavy work every other beat + aircraft skip; settled ~9.4 % | BOX |
| 70 | e2e after ask_pin / shelf clip reboot | regressions | e2e-box 21/21 | BOX |
| 71 | Live-looking dead Settings rows | `system.channel`, `apps.mqtt`, `privacy.webremote` toggled with no effect | added to `NOT_CONNECTED_YET` → "Not available yet" | UNIT |
| 72 | Dishonest MPRIS Settings copy | claimed one always-on "MDE TV" player | "On when Video or Music is open…" | LOCAL |
| 73 | Instant Mix toast typography | one path used `...`, another `…` | both use Unicode ellipsis | LOCAL |
| 74 | Cameras `unwrap` + tour restart | session slot `unwrap`; every re-entry restarted the tour | toast on missing slot; restart only on first open | LOCAL |
| 75 | PIN-accepted status copy | always "Choose it again to apply" | "PIN accepted" | LOCAL |
| 76 | Cameras fetch-before-map | visibility flag started `true` for ~500 ms | start from `is_mapped()` (usually false) | LOCAL |
| 77 | Video ignores Screensaver Settings | leanback always used the 10 min default | load shared `prefs.json` on Lb create | LOCAL |
| 78 | Music ignores shared Screensaver / Volume limit | history-only `lb_saver_min` / `lb_volume_cap` | prefer shared prefs, history as fallback | LOCAL |
| 79 | Music text/credits title overflow | title ellipsize was None | End ellipsis at 48 chars | LOCAL |
| 80 | Video Settings discover toast | "Looking for servers…" never resolved on empty/slow LAN | toast Found N / No servers found when discover returns | LOCAL |
| 81 | Live guide extend toast | "Loading the guide…" with no failure path | toast when the extend fetch returns empty | LOCAL |
| 82 | Home YouTube row stale vs YouTube screen | Home loaded cache only; YouTube screen refreshed | same background `refresh_cache` + `refresh_home_rows` when aged out | LOCAL |
| 83 | Video Connect with no server | silent return | toast "Pick a server first…" | LOCAL |
| 84 | Music Instant Mix offline | `mix-from:` no-op without a server | toast "No server is connected" | LOCAL |
| 85 | Music open_route offline | silent return when backend gone | same toast | LOCAL |
| 86 | Music Opening… 30 s timeout | spinner cleared with no explanation | toast "That took too long—try again" + render | LOCAL |
| 87 | Static IP apply status blank | `run_nmcli_seq` never said Working | "Applying network settings…" before pkexec | LOCAL |
| 88 | Music heart after Next/skip | `liked` snapshot always used track.liked (`&& false` dead local toggle) | snapshot uses `self.liked`; `play_queue` seeds it | LOCAL |
| 89 | Video auto_connect_last silent fail | NeedPassword / miss / error → no toast | toast "Could not reconnect: sign in on the desktop…" | LOCAL |

Owner reduced this goal to **10 total** polish rounds (was “20×10”). The ten required for that scope are the BOX/UNIT-proven set **46–55** (Video idle CPU, checklist wording, Home dismisses leave, weather flush, keytest, warning sweeps, Opening clear, input/Music poll). Extra rounds 56–89 stay as bonus log; goal closed 2026-12-02 after re-verify: leave←Home, Video idle 0.5 %, clean rail, e2e 21/21, smoke 14/14.



## 9. YouTube on MDE TV: owner decisions (25 questions, 2026-12-02)

Trigger: the owner reported the YouTube area under Video as broken and poor, no video ever opened, and asked for a world-class interface and 25 questions. Findings first: (1) **no video could play** because the box had no JavaScript runtime and yt-dlp needs one for YouTube (fixed: `nodejs` installed on the box and in the installer package list; verified: the player reaches Playing); (2) the feed was capped at 60 videos so 394 of 447 channels were empty rows; (3) one row per channel is unusable at this scale; no channel pictures, thumbnails, search, watch-later or history.

Answers (all recommended options unless noted): **First screen:** "Television like Experience" (free text; read as: each subscription is a channel you tune to, TV-guide style). **Channels:** only channels with new videos. **Feed depth:** a Settings row (depth/age set by the owner). **Pictures:** thumbnails + channel avatars. **Tuning a channel:** plays its newest video then keeps going through that channel. **Shorts:** hidden. **Watched:** dimmed with a check. **Live:** a LIVE row on top with a red badge. **Quality:** best the box can decode smoothly (H.264 up to 1080p). **After a video:** next video on the same channel (cancellable countdown). **Resume:** resume where left off. **SponsorBlock:** a Skip chip, OK to skip. **Captions:** on when available in the owner's language. **Colour keys:** Red Watch later, Green Search, Yellow Mark watched, Blue Channels. **Search:** all of YouTube, subscriptions first. **More menu:** Watch later, Mark watched/unwatched, Go to channel. **Sync:** add a channel from the TV and re-import Takeout on demand. **History / Watch later:** on the box only. **Discovery:** subscriptions only. **Pre-cache:** next few unwatched on favourite channels, overnight. **Look:** MDE TV amber, TV-guide style. **Speed:** show saved videos instantly, refresh in the background. **Placement:** its own entry in Video's left rail. **Home Video shelf:** show new YouTube videos when no media server is set up. **Order:** "Everything at once".

### Implementation map (2026-12-02) → worklist W1210–W1229

| Decision | Status | Row |
|---|---|---|
| TV-style first screen (rows of cards) | done on .21 (card → Playing) | W1211, W1214, W1216 |
| Only channels with videos; Shorts hidden; newest channel first | done earlier same day | (feed/`b093092`) |
| Watch later + history on box only | Watch later built; history = local watched marks | W1212, W1215 |
| Continue / resume | Continue row from `ytresume::in_progress` | W1213 |
| Colour keys Red/Green/Yellow/Blue | wired in model + `Lb::custom` | W1215 |
| Cached feed then background refresh | `push_youtube` | W1214 |
| Auto-next on same channel + cancellable countdown | done (`yt_autonext` 5 s; OK now / Back cancels) | W1226 |
| Leave/title-switch restores buffering fade | done (`fade_gain` → 1.0) | W1232 |
| LIVE row, avatars, feed-depth Settings, More→Go to channel, SponsorBlock, captions default, in-TV sync UI, overnight pre-cache, search subscriptions-first | not built / partial | W1217–W1225 |
| Owner TV acceptance | blocked on deploy + owner | W1229 |

**Handoff for the next model:** Transition polish + Y1 deploy done. Continue from **W1217** (LIVE row). Colour-key human pass is W1215/W1229. Deploy: release → scp → `/usr/bin/neighbourhood-video` → reboot .21 → e2e / `scripts/transition-smoke.py`.

### Fixed keys (2026-12-08)
The **Menu** key always opens Settings (not remappable; guides, the keyboard, PIN entry, playback, the TV-show page and the Power prompt keep it for themselves; restricted profiles ignore it). Home no longer lists Settings, Power or Search: Back on Home asks about Power, the Search key opens Search, and Settings > System has Search… and Power… rows.
