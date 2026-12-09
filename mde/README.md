# MDE — Mackes Desktop Environment 2026

Standalone desktop environment for Fedora: a **Rust** platform (`mde-comp` DRM/smithay + `mde-shell` + `mde-control`) with tabs-only windowing intent, iced shell chrome, and a single TOML config store. Login is **seatd + greetd** → `cage` + iced `mde-greeter` (or `agreety` without cage) → `mde-session` (LightDM / labwc / Python shell are not in the default install).

## Install

```bash
cd mde
sudo ./install.sh --profile=workstation
# or shell only:
sudo ./install.sh --profile=minimal
```

Dry-run:

```bash
./install.sh --dry-run --profile=workstation
```

Build uses `CARGO_TARGET_DIR=crates/target-user` and installs binaries under `/usr/bin`.

## MDE Leanback (TV / set-top appliance)

A dedicated Fedora machine that boots straight into the 10-foot Leanback UI (Home, Movies, Shows, Music, Discover,
Settings, HDMI-CEC). No desktop shell, taskbar, browser or terminal is installed.

```bash
cd mde
install/build-leanback.sh                       # as a normal user; needs Rust + the -devel packages of the GTK4 stack
sudo ./install.sh --profile=MDE_Leanback        # add --dry-run first to review
```

It installs: `mde-comp`, `mde-session`, `mde-privileged`, `mde-leanback` (hosts every screen; `mde-tv` is a symlink),
`neighbourhood-video`, `neighbourhood-music`, `mde-mediacached`; seatd + greetd autologin for a locked `leanback` user;
GStreamer, codecs (RPM Fusion), ffmpeg, yt-dlp, Node.js; libcec, PipeWire, Bluetooth, NetworkManager, KDE Connect;
firewalld zone, snapper, Plymouth/GRUB branding. Needs Fedora 43+ and Intel graphics for hardware decode.

**Connect it to your media servers.** Optional: Jellyfin, Airsonic/Subsonic, and Sonarr/Radarr/Prowlarr/NZBGet
(`mde/server/arr-stack/install.sh` sets those up on a Podman host). Put their addresses and API keys in
`/home/leanback/.config/mde/arr.json` (mode 0600, owner `leanback`); see `data/mde-tv/arr.json.example` (the keys the TV uses). Never commit it.

## Sessions

At greetd you get:

- **Mackes Desktop Environment** — `mde.desktop` → `mde-session` → `mde-comp --session` + `mde-shell`

## Layout

| Path | Purpose |
|------|---------|
| `/usr/bin/mde-session`, `mde-comp`, `mde-shell`, `mde-control`, `mde-greeter` | Session, DRM compositor (+ ctl socket), shell, Settings, graphical greeter |
| `/usr/bin/mde-privileged` | Polkit-gated helper |
| `~/.config/mde/config.toml` | Single config store (Config Editor in Settings) |
| `/usr/share/wayland-sessions/mde.desktop` | Login session |
| `/etc/greetd/config.toml` | Greeter stage (`cage -s -- mde-comp greeter` or `agreety` → `mde-session`; Fedora user `greetd`) |

## Uninstall

```bash
sudo ./install.sh --uninstall
sudo ./install.sh --uninstall --purge-config
```

Other desktop environments are **not** removed.

## Profiles

- **minimal** — seatd/greetd + Rust platform + plumbing
- **workstation** — minimal + baseline apps / firewalld / plymouth

## Cutover / smoke

```bash
cd mde/crates
./scripts/smoke.sh
```

See `crates/CUTOVER.md` for the one-laptop manual checklist.

## Neighbourhood Music

```bash
cd mde/crates && cargo build --release -p mde-music
sudo ./data/neighbourhood-music/install.sh
```
