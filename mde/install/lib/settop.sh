#!/usr/bin/env bash
# MDE TV — Settop_Box profile (W1113). Spec: mde/crates/EPIC-MDE-TV.md.
# Install-only: this profile installs its own package list and never the
# desktop shell, taskbar, start menu, file manager, browser or terminal.
# shellcheck disable=SC2034

# Session plumbing: seatd for the compositor, greetd for autologin (W1114).
# No cage: the greeter is not used on an autologin appliance.
SETTOP_SESSION_PKGS=(
  seatd greetd polkit
)

# Runtime libraries for mde-comp and the GTK4 Lean Back host (binaries are
# prebuilt; nothing here pulls a compiler or -devel package).
SETTOP_RUNTIME_PKGS=(
  gtk4 libadwaita libseat libinput mesa-libgbm libxkbcommon mesa-dri-drivers libwayland-server
  mesa-vulkan-drivers xdg-desktop-portal glib-networking sqlite libsecret
  gnome-keyring
  # The Lean Back type system: IBM Plex Sans (UI), Mono (numbers and times), Serif (notes) and Sans Condensed (dense lists).
  ibm-plex-sans-fonts ibm-plex-mono-fonts ibm-plex-serif-fonts google-noto-color-emoji-fonts
)

# Video: GStreamer + codecs. RPM Fusion supplies the Intel media driver and
# libavcodec-freeworld (H.264/HEVC); see t480-no-h264-hevc-hwdecode.
SETTOP_MEDIA_PKGS=(
  gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-libav
  gstreamer1-vaapi libva-utils libavcodec-freeworld
  # YouTube search and playback (Neighbourhood Video) run through yt-dlp: without it the YouTube shelf and shared links
  # cannot play (found on the real box).
  yt-dlp
  # ffmpeg/ffprobe: the player (stills, probes) and Music (transcode, tag probe) call them. RPM Fusion's ffmpeg matches the ffmpeg-libs behind libavcodec-freeworld (Fedora's ffmpeg-free conflicts).
  ffmpeg
  # yt-dlp needs a JavaScript runtime to solve YouTube's challenges; without one only some formats resolve and playback never
  # starts (found on the real box 2026-12-02). Node.js is the Fedora-packaged one (installed without weak deps: ~80 MB, no docs).
  nodejs
)

# The Intel media driver (iHD) is in RPM Fusion NONFREE, unlike the codecs above (free). Installed on its own so a
# machine where nonfree cannot be enabled still gets everything else, with a warning instead of a failed group.
SETTOP_MEDIA_HW_PKGS=(
  intel-media-driver
)

# Remote control, CEC, IR, audio, Bluetooth, network.
SETTOP_DEVICE_PKGS=(
  libcec v4l-utils
  pipewire pipewire-pulseaudio wireplumber rtkit bluez
  NetworkManager NetworkManager-wifi chrony
)

# KDE Connect daemon (phone as remote, keyboard and share target). Installed WITHOUT weak dependencies in its own step
# (settop_install_kdeconnect): it still pulls ~110 packages (Qt6, KF6), so it must not be part of the main groups.
SETTOP_PHONE_PKGS=(
  kdeconnectd
)

# Admin plumbing: firewall, ssh (installed, left disabled), snapshots, disk health.
SETTOP_ADMIN_PKGS=(
  firewalld openssh-server btrfs-progs snapper smartmontools
)

# Boot branding (W1115) and branding asset rendering (W1112).
SETTOP_BOOT_PKGS=(
  plymouth plymouth-plugin-script plymouth-scripts librsvg2-tools
)

# The complete list, for --dry-run output and the smoke test (W1120).
settop_all_pkgs() {
  printf '%s\n' \
    "${SETTOP_SESSION_PKGS[@]}" "${SETTOP_RUNTIME_PKGS[@]}" \
    "${SETTOP_MEDIA_PKGS[@]}" "${SETTOP_MEDIA_HW_PKGS[@]}" "${SETTOP_PHONE_PKGS[@]}" "${SETTOP_DEVICE_PKGS[@]}" \
    "${SETTOP_ADMIN_PKGS[@]}" "${SETTOP_BOOT_PKGS[@]}"
}

# Packages the workstation profile installs that must never reach a Settop_Box.
SETTOP_FORBIDDEN_PKGS=(
  firefox terminator vlc mousepad ristretto xarchiver dnfdragora
  Thunar thunar-volman thunar-archive-plugin xfce4-taskmanager
  cage gcc libseat-devel
)

is_settop_profile() { [[ "${MDE_PROFILE:-}" == "MDE_Leanback" || "${MDE_PROFILE:-}" == "Settop_Box" ]]; }

# RPM Fusion: FREE carries libavcodec-freeworld (H.264/HEVC for GStreamer), NONFREE carries intel-media-driver.
settop_enable_rpmfusion() {
  local ver flavour
  ver="${WS_FEDORA_VER:-$(rpm -E %fedora 2>/dev/null || echo 0)}"
  for flavour in free nonfree; do
    if rpm -q "rpmfusion-${flavour}-release" >/dev/null 2>&1; then
      info "RPM Fusion $flavour already enabled"
      continue
    fi
    run_or_skip "rpmfusion-$flavour" dnf_yes install \
      "https://mirrors.rpmfusion.org/$flavour/fedora/rpmfusion-${flavour}-release-${ver}.noarch.rpm"
  done
}

settop_install_packages() {
  info "Settop_Box: installing its own package list only (no desktop apps)"
  settop_enable_rpmfusion
  mde_ensure_pkgs "settop-session" "${SETTOP_SESSION_PKGS[@]}"
  mde_ensure_pkgs "settop-runtime" "${SETTOP_RUNTIME_PKGS[@]}"
  mde_ensure_pkgs "settop-media" "${SETTOP_MEDIA_PKGS[@]}"
  # Hardware decode driver: its own step, so a failure is a warning, not the loss of every codec above.
  mde_ensure_pkgs "settop-media-hw" "${SETTOP_MEDIA_HW_PKGS[@]}" || warn "Settop_Box: no hardware video decode driver installed (software decode only, 720p)"
  mde_ensure_pkgs "settop-devices" "${SETTOP_DEVICE_PKGS[@]}"
  mde_ensure_pkgs "settop-admin" "${SETTOP_ADMIN_PKGS[@]}"
  mde_ensure_pkgs "settop-boot" "${SETTOP_BOOT_PKGS[@]}"
  mde_drop_legacy
}

# Dry-run summary: every package, so the owner can review before a real run.
settop_dry_run_report() {
  local n
  n="$(settop_all_pkgs | wc -l)"
  info "DRY-RUN: MDE_Leanback package set ($n packages):"
  settop_all_pkgs | sed 's/^/  - /' >&2
  info "DRY-RUN: forbidden on this profile: ${SETTOP_FORBIDDEN_PKGS[*]}"
}

# Warn about desktop packages already present (a leftover workstation install).
settop_report_forbidden() {
  local p found=()
  for p in "${SETTOP_FORBIDDEN_PKGS[@]}"; do
    rpm -q "$p" >/dev/null 2>&1 && found+=("$p")
  done
  ((${#found[@]})) && warn "Settop_Box: desktop packages present (not removed): ${found[*]}"
  return 0
}

# --- Session, user and autologin (W1114) --------------------------------------

SETTOP_USER="${SETTOP_USER:-leanback}"
SETTOP_GROUPS="seat,video,input,audio,render"

# Dedicated, password-locked appliance user. Idempotent.
settop_create_user() {
  if is_dry_run; then
    info "DRY-RUN: create user $SETTOP_USER (groups $SETTOP_GROUPS, password locked)"
    return 0
  fi
  if ! getent passwd "$SETTOP_USER" >/dev/null 2>&1; then
    useradd -m -s /bin/bash -c "MDE TV" "$SETTOP_USER"
    passwd -l "$SETTOP_USER" >/dev/null 2>&1 || true
  fi
  local g
  for g in ${SETTOP_GROUPS//,/ }; do
    if getent group "$g" >/dev/null 2>&1; then
      usermod -aG "$g" "$SETTOP_USER" 2>/dev/null || true
    fi
  done
}

# Session entry (login-manager list) and the launcher it runs.
settop_install_session() {
  if is_dry_run; then
    info "DRY-RUN: install $MDE_DATA/wayland-sessions/mde-settop.desktop and $MDE_BIN/mde-settop-session"
    return 0
  fi
  mkdir -p "$MDE_DATA/wayland-sessions" "$MDE_BIN"
  install -m 0644 "$MDE_ROOT/data/wayland-sessions/mde-settop.desktop" \
    "$MDE_DATA/wayland-sessions/mde-settop.desktop"
  install -m 0755 "$MDE_ROOT/install/bin/mde-settop-session" "$MDE_BIN/mde-settop-session"
}

# greetd: autologin the appliance user straight into the session. After a
# logout or session exit greetd falls back to a text login on VT1; TTY2 is
# the maintenance console. The desktop profile's graphical greeter is not used.
settop_greetd_config() {
  cat <<CFG
# MDE TV (Settop_Box) - written by mde/install.sh
[terminal]
vt = 1

[default_session]
command = "agreety --cmd $MDE_BIN/mde-settop-session"
user = "greetd"

[initial_session]
command = "$MDE_BIN/mde-settop-session"
user = "$SETTOP_USER"
CFG
}

settop_write_greetd_config() {
  if is_dry_run; then
    info "DRY-RUN: write /etc/greetd/config.toml (autologin $SETTOP_USER -> mde-settop-session):"
    settop_greetd_config | sed 's/^/  | /' >&2
    return 0
  fi
  mkdir -p /etc/greetd
  settop_greetd_config >/etc/greetd/config.toml
  usermod -aG seat,video,input greetd 2>/dev/null || true
}

# --- System identity, firewall, storage layout (W1117-W1119) -------------------
# SETTOP_ROOT prefixes every path these functions write, so tests can run them
# against a temp directory. It is empty on a real install.

SETTOP_ROOT="${SETTOP_ROOT:-}"
SETTOP_HOSTNAME_DEFAULT="mde-tv"
SETTOP_MEDIA_DIR="${SETTOP_MEDIA_DIR:-/var/lib/mde-media}"

# Remote-test mode: do not lock the machine out (keep sshd, leave the firewall as it was).
settop_safe_remote() { [[ "${SETTOP_SAFE_REMOTE:-0}" == "1" ]]; }

settop_write() {  # settop_write <path> ; content on stdin
  local path="${SETTOP_ROOT}$1"
  mkdir -p "$(dirname "$path")"
  cat >"$path"
}

# W1117: identity. /usr/lib/os-release is owned by Fedora's RPM, so the variant
# lives in its own file (/etc/mde-tv-release) instead of forking that file.
settop_identity() {
  if is_dry_run; then
    info "DRY-RUN: identity: /etc/mde-tv-release, /etc/issue + motd banner, hostname $SETTOP_HOSTNAME_DEFAULT (if default), sshd disabled, getty on TTY2 kept"
    return 0
  fi
  settop_write /etc/mde-tv-release <<EOF
NAME="MDE Leanback"
VARIANT="MDE Leanback"
VARIANT_ID=mde-leanback
VERSION="${MDE_VERSION_FULL:-2026.0}"
PROFILE=MDE_Leanback
EOF
  # TTY2 is the maintenance console; the banner says so and shows the address.
  settop_write /etc/issue <<'EOF'
MDE Leanback maintenance console (\l)
Address: \4  Host: \n
EOF
  settop_write /etc/motd <<'EOF'
MDE Leanback maintenance console. The TV session runs on VT1.
Settings > System > Diagnostics has logs; changes here are not tracked by the appliance.
EOF
  if [[ -z "$SETTOP_ROOT" ]]; then
    local cur
    cur="$(hostnamectl --static 2>/dev/null || hostname)"
    case "$cur" in
      ""|localhost|localhost.localdomain|fedora) hostnamectl set-hostname "$SETTOP_HOSTNAME_DEFAULT" 2>/dev/null || true ;;
    esac
    # sshd is installed but stays off until the owner enables it behind the PIN.
    # SETTOP_SAFE_REMOTE=1 (remote testing on a machine you reach over ssh) keeps it running.
    if settop_safe_remote; then
      warn "SETTOP_SAFE_REMOTE=1: sshd left enabled (an appliance would disable it)"
    else
      systemctl disable --now sshd.service >/dev/null 2>&1 || true
    fi
  fi
}

# W1118: firewall. A dedicated zone with nothing open; features open their own
# service through mde-tv-firewall while they are enabled.
settop_firewall() {
  if is_dry_run; then
    info "DRY-RUN: firewalld zone mde-tv (default zone, only dhcpv6-client) + $MDE_BIN/mde-tv-firewall helper"
    return 0
  fi
  mkdir -p "${SETTOP_ROOT}/etc/firewalld/zones" "${SETTOP_ROOT}$MDE_BIN"
  install -m 0644 "$MDE_ROOT/data/mde-tv/firewalld/mde-tv.xml" \
    "${SETTOP_ROOT}/etc/firewalld/zones/mde-tv.xml"
  install -m 0755 "$MDE_ROOT/install/bin/mde-tv-firewall" "${SETTOP_ROOT}$MDE_BIN/mde-tv-firewall"
  if [[ -z "$SETTOP_ROOT" ]]; then
    if settop_safe_remote; then
      # The zone file is installed (so it can be tried by hand) but nothing is switched on: a closed firewall on a
      # machine you reach over ssh, or that serves other things, would cut it off at the next boot.
      warn "SETTOP_SAFE_REMOTE=1: firewalld not enabled and the default zone left alone"
    else
      firewall-offline-cmd --set-default-zone=mde-tv >/dev/null 2>&1 || warn "could not set the default firewall zone"
      systemctl enable firewalld.service >/dev/null 2>&1 || true
    fi
  fi
}

settop_root_fstype() {
  echo "${SETTOP_ROOT_FSTYPE:-$(findmnt -no FSTYPE / 2>/dev/null || echo unknown)}"
}

# W1119: the media cache lives in its own Btrfs subvolume, so root snapshots
# (taken before updates) never include it (snapshots do not descend into nested
# subvolumes) and the cache is never rolled back. Without Btrfs the cache is a
# plain directory and rollback is unavailable, which is reported.
settop_storage_layout() {
  local fs; fs="$(settop_root_fstype)"
  if is_dry_run; then
    info "DRY-RUN: storage: / is $fs; $SETTOP_MEDIA_DIR as a Btrfs subvolume (compression off) + snapper root config, or a plain directory with a warning"
    return 0
  fi
  local media="${SETTOP_ROOT}$SETTOP_MEDIA_DIR"
  mkdir -p "$(dirname "$media")"
  if [[ "$fs" == "btrfs" ]]; then
    if [[ ! -d "$media" ]]; then
      btrfs subvolume create "$media" >/dev/null
    fi
    btrfs property set "$media" compression none >/dev/null 2>&1 || true
    if [[ -f "${SETTOP_ROOT}/etc/snapper/configs/root" ]] || snapper list-configs 2>/dev/null | grep -q '^root'; then
      info "snapper root config already present"
    else
      snapper -c root create-config / >/dev/null 2>&1 || warn "snapper create-config failed"
      settop_write /etc/snapper/configs/root <"$MDE_ROOT/data/mde-tv/snapper/root.conf"
    fi
  else
    mkdir -p "$media"
    warn "root filesystem is $fs, not btrfs: no snapshots or rollback; $media is a plain directory"
  fi
  if [[ -z "$SETTOP_ROOT" ]]; then
    chown "$SETTOP_USER:$SETTOP_USER" "$media" 2>/dev/null || true
  fi
}

# --- Branding assets (W1112) ----------------------------------------------------
SETTOP_BRAND_DIR="${SETTOP_BRAND_DIR:-/usr/share/mde-tv/branding}"

# Copy the SVG sources and render a PNG for every screen tier, so the boot
# splash and the UI never upscale or need a font.
settop_install_branding() {
  if is_dry_run; then
    info "DRY-RUN: install MDE TV branding to $SETTOP_BRAND_DIR (SVGs + PNGs for 720p/1080p/1440p/4K)"
    return 0
  fi
  local dest="${SETTOP_ROOT}$SETTOP_BRAND_DIR"
  mkdir -p "$dest/png"
  install -m 0644 "$MDE_ROOT"/data/mde-tv/branding/*.svg "$MDE_ROOT/data/mde-tv/branding/palette.toml" "$dest/"
  "$MDE_ROOT/data/mde-tv/branding/render.sh" "$dest/png" >/dev/null || warn "branding render failed"
}

# --- Plymouth boot splash (W1115) -----------------------------------------------
SETTOP_PLYMOUTH_DIR="/usr/share/plymouth/themes/mde-tv"
SETTOP_KERNEL_ARGS="rhgb quiet splash loglevel=3 vt.global_cursor_default=0"

# Theme files, the wordmark (4K art, scaled down by the script) and the progress bar.
settop_install_plymouth() {
  if is_dry_run; then
    info "DRY-RUN: install Plymouth theme mde-tv to $SETTOP_PLYMOUTH_DIR, plymouth-set-default-theme mde-tv -R, grubby --args=\"$SETTOP_KERNEL_ARGS\""
    return 0
  fi
  local dest="${SETTOP_ROOT}$SETTOP_PLYMOUTH_DIR" src="$MDE_ROOT/data/mde-tv"
  mkdir -p "$dest"
  install -m 0644 "$src/plymouth/mde-tv.plymouth" "$src/plymouth/mde-tv.script" "$dest/"
  if [[ -f "${SETTOP_ROOT}$SETTOP_BRAND_DIR/png/wordmark-2160.png" ]]; then
    install -m 0644 "${SETTOP_ROOT}$SETTOP_BRAND_DIR/png/wordmark-2160.png" "$dest/wordmark.png"
  else
    "$src/branding/render.sh" --one "$src/branding/wordmark.svg" 1152 "$dest/wordmark.png"
  fi
  "$src/branding/render.sh" --one "$src/branding/pulse.svg" 400 "$dest/pulse.png"
  if [[ -z "$SETTOP_ROOT" ]]; then
    # shellcheck disable=SC2086
    plymouth-set-default-theme mde-tv -R >/dev/null 2>&1 || warn "could not set the Plymouth theme"
    # shellcheck disable=SC2086
    grubby --update-kernel=ALL --args="$SETTOP_KERNEL_ARGS" >/dev/null 2>&1 || warn "grubby failed"
  fi
}

# --- GRUB: hidden menu, MDE TV theme (W1116) ------------------------------------
SETTOP_GRUB_DEFAULT="${SETTOP_GRUB_DEFAULT:-/etc/default/grub}"
SETTOP_GRUB_THEME_DIR="${SETTOP_GRUB_THEME_DIR:-/boot/grub2/themes/mde-tv}"

# Set KEY=value in a shell-style defaults file: replace the line if present, else append.
settop_set_var() {  # settop_set_var <file> <KEY> <value>
  local file="$1" key="$2" value="$3"
  if grep -q "^${key}=" "$file" 2>/dev/null; then
    sed -i "s|^${key}=.*|${key}=${value}|" "$file"
  else
    printf '%s=%s\n' "$key" "$value" >>"$file"
  fi
}

# The menu stays hidden and boots at once; Esc shows it. Snapshot boot entries are not part of
# this task: grub-btrfs is not in Fedora, so they come with the rollback flow (W1192).
settop_install_grub() {
  if is_dry_run; then
    info "DRY-RUN: GRUB hidden menu (GRUB_TIMEOUT_STYLE=hidden, GRUB_TIMEOUT=0) + theme $SETTOP_GRUB_THEME_DIR, then grub2-mkconfig"
    return 0
  fi
  local conf="${SETTOP_ROOT}$SETTOP_GRUB_DEFAULT" tdir="${SETTOP_ROOT}$SETTOP_GRUB_THEME_DIR" src="$MDE_ROOT/data/mde-tv"
  if [[ ! -f "$conf" ]]; then
    warn "no $SETTOP_GRUB_DEFAULT: skipping the GRUB theme"
    return 0
  fi
  mkdir -p "$tdir"
  install -m 0644 "$src/grub/theme.txt" "$tdir/theme.txt"
  if [[ -f "${SETTOP_ROOT}$SETTOP_BRAND_DIR/png/wordmark-1080.png" ]]; then
    install -m 0644 "${SETTOP_ROOT}$SETTOP_BRAND_DIR/png/wordmark-1080.png" "$tdir/wordmark.png"
  else
    "$src/branding/render.sh" --one "$src/branding/wordmark.svg" 400 "$tdir/wordmark.png"
  fi
  settop_set_var "$conf" GRUB_TIMEOUT_STYLE hidden
  settop_set_var "$conf" GRUB_TIMEOUT 0
  settop_set_var "$conf" GRUB_TERMINAL_OUTPUT '"gfxterm"'
  settop_set_var "$conf" GRUB_GFXMODE auto
  settop_set_var "$conf" GRUB_GFXPAYLOAD_LINUX keep
  settop_set_var "$conf" GRUB_THEME "\"$SETTOP_GRUB_THEME_DIR/theme.txt\""
  if [[ -z "$SETTOP_ROOT" ]]; then
    grub2-mkconfig -o /boot/grub2/grub.cfg >/dev/null 2>&1 || warn "grub2-mkconfig failed"
  fi
}

# --- Binaries (W1124b) ----------------------------------------------------------
# Default: a prebuilt tree (target-user) if present, else the plain cargo release dir. Override with SETTOP_BIN_SRC.
if [[ -z "${SETTOP_BIN_SRC:-}" ]]; then
  if [[ -x "$MDE_ROOT/crates/target-user/release/mde-leanback" ]]; then SETTOP_BIN_SRC="$MDE_ROOT/crates/target-user/release"
  else SETTOP_BIN_SRC="$MDE_ROOT/crates/target/release"; fi
fi
# Needed for the session to start at all; a missing one stops the install.
SETTOP_BINS_REQUIRED=(mde-comp mde-session mde-privileged mde-leanback)
# Desktop mouse-UI binaries. The set-top hosts Video and Music in mde-leanback; a missing app binary is only a warning.
SETTOP_BINS_APPS=(neighbourhood-video neighbourhood-music mde-mediacached)

settop_install_binaries() {
  if is_dry_run; then
    info "DRY-RUN: install ${SETTOP_BINS_REQUIRED[*]} (required) and ${SETTOP_BINS_APPS[*]} from $SETTOP_BIN_SRC to $MDE_BIN"
    return 0
  fi
  local dest="${SETTOP_ROOT}$MDE_BIN" b missing=()
  mkdir -p "$dest"
  for b in "${SETTOP_BINS_REQUIRED[@]}"; do
    if [[ -x "$SETTOP_BIN_SRC/$b" ]]; then install -m 0755 "$SETTOP_BIN_SRC/$b" "$dest/$b"; else missing+=("$b"); fi
  done
  if ((${#missing[@]})); then
    die "MDE_Leanback: missing required binaries in $SETTOP_BIN_SRC: ${missing[*]} (build first: install/build-leanback.sh, or set SETTOP_BIN_SRC)"
  fi
  for b in "${SETTOP_BINS_APPS[@]}"; do
    if [[ -x "$SETTOP_BIN_SRC/$b" ]]; then install -m 0755 "$SETTOP_BIN_SRC/$b" "$dest/$b"; else warn "Settop_Box: $b not built, skipped"; fi
  done
}

# --- KDE Connect (W1174) -----------------------------------------------------------
# The daemon is a Qt Widgets program that aborts without a Qt platform plugin, and a bare D-Bus activation gives it
# no display, so it runs from its own user unit on Qt's offscreen platform (found by running it for real).
# Per-device plugin settings only exist once a phone pairs, so they cannot be preset here: the risky plugins are
# switched off after each pairing (leanback::kdeconnect::lockdown_calls).
settop_install_kdeconnect() {
  if is_dry_run; then
    info "DRY-RUN: install kdeconnectd (no weak deps), user unit mde-kdeconnectd.service enabled for every user session"
    return 0
  fi
  if ! rpm -q kdeconnectd >/dev/null 2>&1 && [[ -z "$SETTOP_ROOT" ]]; then
    run_or_skip "settop-phone" dnf_yes install --setopt=install_weak_deps=False "${SETTOP_PHONE_PKGS[@]}"
  fi
  local unitdir="${SETTOP_ROOT}/usr/lib/systemd/user" wants="${SETTOP_ROOT}/etc/systemd/user/default.target.wants"
  mkdir -p "$unitdir" "$wants"
  # The user name goes into a unit file: only a plain account name is accepted (same check as the polkit rule).
  [[ "$SETTOP_USER" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || die "SETTOP_USER is not a plain account name: $SETTOP_USER"
  sed "s/@USER@/$SETTOP_USER/g" "$MDE_ROOT/data/mde-tv/kdeconnect/mde-kdeconnectd.service" >"$unitdir/mde-kdeconnectd.service"
  chmod 0644 "$unitdir/mde-kdeconnectd.service"
  # Same effect as `systemctl --global enable`, and it works against a temp root too.
  ln -sf /usr/lib/systemd/user/mde-kdeconnectd.service "$wants/mde-kdeconnectd.service"
}

# --- Media cache service (W1186) ----------------------------------------------------
# org.mde.MediaCache on the session bus, as a user unit for the appliance user only (ConditionUser), allowed to write
# nowhere but the cache volume. Enabled the same way as the KDE Connect unit, which also works against a temp root.
settop_install_mediacache() {
  if is_dry_run; then
    info "DRY-RUN: user unit mde-mediacached.service (org.mde.MediaCache), enabled for every user session"
    return 0
  fi
  local unitdir="${SETTOP_ROOT}/usr/lib/systemd/user" wants="${SETTOP_ROOT}/etc/systemd/user/default.target.wants"
  mkdir -p "$unitdir" "$wants"
  [[ "$SETTOP_USER" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || die "SETTOP_USER is not a plain account name: $SETTOP_USER"
  sed "s/@USER@/$SETTOP_USER/g" "$MDE_ROOT/data/mde-tv/mediacache/mde-mediacached.service" >"$unitdir/mde-mediacached.service"
  chmod 0644 "$unitdir/mde-mediacached.service"
  ln -sf /usr/lib/systemd/user/mde-mediacached.service "$wants/mde-mediacached.service"
}

# --- remote receivers: read access to their raw HID reports (colour buttons arrive only that way on some receivers) ----
# --- Between-media clips: MBO ident + nature footage ---------------------------------------------------------------
# The idents are generated with ffmpeg and the nature library is fetched from free sources (tools/fetch-nature.py), both
# into /var/lib/mde-media. A one-shot service does it on the first boot with a network, so the install stays offline-safe
# and fast. Optional keys (PEXELS_API_KEY, PIXABAY_API_KEY) go in /etc/mde-tv/nature.env.
settop_install_nature() {
  if is_dry_run; then
    info "DRY-RUN: install mde-fetch-nature and mde-make-idents to $MDE_BIN, unit mde-nature-fetch.service (first boot with network builds /var/lib/mde-media/nature and the idents)"
    return 0
  fi
  local root="${SETTOP_ROOT:-}"
  install -m 0755 "$MDE_ROOT/tools/fetch-nature.py" "${root}$MDE_BIN/mde-fetch-nature"
  install -m 0755 "$MDE_ROOT/tools/make-transitions.py" "${root}$MDE_BIN/mde-make-idents"
  mkdir -p "${root}/var/lib/mde-media/nature" "${root}/var/lib/mde-media/transitions" "${root}/etc/mde-tv" "${root}/usr/share/mde-tv/music"
  install -m 0644 "$MDE_ROOT"/data/mde-tv/music/*.mp3 "${root}/usr/share/mde-tv/music/"
  [[ -f "${root}/etc/mde-tv/nature.env" ]] || printf '# PEXELS_API_KEY=\n# PIXABAY_API_KEY=\n' >"${root}/etc/mde-tv/nature.env"
  mkdir -p "${root}/usr/lib/systemd/system" "${root}/etc/systemd/system/multi-user.target.wants"
  cat >"${root}/usr/lib/systemd/system/mde-nature-fetch.service" <<UNIT
[Unit]
Description=MDE TV: build the nature clip library and station idents (first boot)
After=network-online.target
Wants=network-online.target
ConditionPathExists=!/var/lib/mde-media/nature/index.json

[Service]
Type=oneshot
EnvironmentFile=-/etc/mde-tv/nature.env
ExecStartPre=-$MDE_BIN/mde-make-idents --out /var/lib/mde-media/transitions
ExecStart=$MDE_BIN/mde-fetch-nature --dir /var/lib/mde-media/nature
Nice=15
IOSchedulingClass=idle
TimeoutStartSec=3h

[Install]
WantedBy=multi-user.target
UNIT
  chmod 0644 "${root}/usr/lib/systemd/system/mde-nature-fetch.service"
  ln -sf /usr/lib/systemd/system/mde-nature-fetch.service "${root}/etc/systemd/system/multi-user.target.wants/mde-nature-fetch.service"
}

settop_install_udev() {
  if is_dry_run; then
    info "DRY-RUN: install udev rule 70-mde-tv-remote.rules (group input may read remote receivers' hidraw nodes)"
    return 0
  fi
  local rules="${SETTOP_ROOT}/etc/udev/rules.d"
  mkdir -p "$rules"
  install -m 0644 "$MDE_ROOT/data/mde-tv/udev/70-mde-tv-remote.rules" "$rules/70-mde-tv-remote.rules"
}

# --- polkit: the helper's one action and the rule for the appliance user (W1149) ----
settop_install_polkit() {
  if is_dry_run; then
    info "DRY-RUN: install polkit action org.mde.tv.admin + rule allowing only $SETTOP_USER's active local session"
    return 0
  fi
  local actions="${SETTOP_ROOT}/usr/share/polkit-1/actions" rules="${SETTOP_ROOT}/etc/polkit-1/rules.d"
  mkdir -p "$actions" "$rules"
  install -m 0644 "$MDE_ROOT/data/mde-tv/polkit/org.mde.tv.policy" "$actions/org.mde.tv.policy"
  # The user name goes into a JavaScript string: only a plain account name is accepted.
  [[ "$SETTOP_USER" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || die "SETTOP_USER is not a plain account name: $SETTOP_USER"
  sed "s/@USER@/$SETTOP_USER/g" "$MDE_ROOT/data/mde-tv/polkit/50-mde-tv.rules.in" >"$rules/50-mde-tv.rules"
  chmod 0644 "$rules/50-mde-tv.rules"
}

# --- Plymouth hand-off to the compositor (found on the real box) ------------------------------------------------------
# systemd's plymouth-quit.service ends Plymouth the moment boot finishes (and starts greetd 4 ms later), so the splash
# vanished before mde-comp drew a frame. `--retain-splash` leaves the last splash image on screen until the compositor's
# first frame replaces it. (The `--retain-splash` call in mde-tv came too late: Plymouth was already gone.)
settop_install_plymouth_retain() {
  if is_dry_run; then
    info "DRY-RUN: plymouth-quit.service drop-in: plymouth quit --retain-splash"
    return 0
  fi
  local d="${SETTOP_ROOT}/etc/systemd/system/plymouth-quit.service.d"
  mkdir -p "$d"
  cat >"$d/10-mde-tv.conf" <<'CONF'
# MDE TV: keep the last splash frame on screen until the compositor draws its first frame.
[Service]
ExecStart=
ExecStart=-/usr/bin/plymouth quit --retain-splash
CONF
  if [[ -z "$SETTOP_ROOT" ]]; then
    systemctl daemon-reload >/dev/null 2>&1 || true
  fi
}

# --- Boot time (W1197) ------------------------------------------------------------------------------------------------
# Measured on the real box: NetworkManager-wait-online took 3.3 s of a 7.0 s userspace and sat on the critical path
# (network.target -> remote-fs.target -> systemd-user-sessions -> greetd). Home renders from cached shelves and shows its
# own "no network" state, so the box does not wait for the network. Masking it with a symlink to /dev/null works against
# a temp root too; network-online.target is still reached, just without waiting.
settop_fast_boot() {
  if is_dry_run; then
    info "DRY-RUN: mask NetworkManager-wait-online.service (keeps it off the boot critical path)"
    return 0
  fi
  local d="${SETTOP_ROOT}/etc/systemd/system"
  mkdir -p "$d"
  ln -sfn /dev/null "$d/NetworkManager-wait-online.service"
  if [[ -z "$SETTOP_ROOT" ]]; then
    systemctl daemon-reload >/dev/null 2>&1 || true
  fi
}
