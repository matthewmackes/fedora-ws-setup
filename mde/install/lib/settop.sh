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
  gtk4 libadwaita libseat libinput mesa-libgbm libxkbcommon mesa-dri-drivers
  mesa-vulkan-drivers xdg-desktop-portal glib-networking sqlite libsecret
  gnome-keyring
)

# Video: GStreamer + codecs. RPM Fusion supplies the Intel media driver and
# libavcodec-freeworld (H.264/HEVC); see t480-no-h264-hevc-hwdecode.
SETTOP_MEDIA_PKGS=(
  gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-libav
  gstreamer1-vaapi libva-utils intel-media-driver libavcodec-freeworld
)

# Remote control, CEC, IR, audio, Bluetooth, network.
SETTOP_DEVICE_PKGS=(
  libcec v4l-utils
  pipewire pipewire-pulseaudio wireplumber rtkit bluez
  NetworkManager NetworkManager-wifi chrony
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
    "${SETTOP_MEDIA_PKGS[@]}" "${SETTOP_DEVICE_PKGS[@]}" \
    "${SETTOP_ADMIN_PKGS[@]}" "${SETTOP_BOOT_PKGS[@]}"
}

# Packages the workstation profile installs that must never reach a Settop_Box.
SETTOP_FORBIDDEN_PKGS=(
  firefox terminator vlc mousepad ristretto xarchiver dnfdragora
  Thunar thunar-volman thunar-archive-plugin xfce4-taskmanager
  cage gcc libseat-devel
)

is_settop_profile() { [[ "${MDE_PROFILE:-}" == "Settop_Box" ]]; }

# RPM Fusion free carries intel-media-driver and libavcodec-freeworld.
settop_enable_rpmfusion() {
  if rpm -q rpmfusion-free-release >/dev/null 2>&1; then
    info "RPM Fusion free already enabled"
    return 0
  fi
  local ver
  ver="${WS_FEDORA_VER:-$(rpm -E %fedora 2>/dev/null || echo 0)}"
  run_or_skip "rpmfusion-free" dnf_yes install \
    "https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-${ver}.noarch.rpm"
}

settop_install_packages() {
  info "Settop_Box: installing its own package list only (no desktop apps)"
  settop_enable_rpmfusion
  mde_ensure_pkgs "settop-session" "${SETTOP_SESSION_PKGS[@]}"
  mde_ensure_pkgs "settop-runtime" "${SETTOP_RUNTIME_PKGS[@]}"
  mde_ensure_pkgs "settop-media" "${SETTOP_MEDIA_PKGS[@]}"
  mde_ensure_pkgs "settop-devices" "${SETTOP_DEVICE_PKGS[@]}"
  mde_ensure_pkgs "settop-admin" "${SETTOP_ADMIN_PKGS[@]}"
  mde_ensure_pkgs "settop-boot" "${SETTOP_BOOT_PKGS[@]}"
  mde_drop_legacy
}

# Dry-run summary: every package, so the owner can review before a real run.
settop_dry_run_report() {
  local n
  n="$(settop_all_pkgs | wc -l)"
  info "DRY-RUN: Settop_Box package set ($n packages):"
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
NAME="MDE TV"
VARIANT="MDE TV"
VARIANT_ID=mde-tv
VERSION="${MDE_VERSION_FULL:-2026.0}"
PROFILE=Settop_Box
EOF
  # TTY2 is the maintenance console; the banner says so and shows the address.
  settop_write /etc/issue <<'EOF'
MDE TV maintenance console (\l)
Address: \4  Host: \n
EOF
  settop_write /etc/motd <<'EOF'
MDE TV maintenance console. The TV session runs on VT1.
Settings > System > Diagnostics has logs; changes here are not tracked by the appliance.
EOF
  if [[ -z "$SETTOP_ROOT" ]]; then
    local cur
    cur="$(hostnamectl --static 2>/dev/null || hostname)"
    case "$cur" in
      ""|localhost|localhost.localdomain|fedora) hostnamectl set-hostname "$SETTOP_HOSTNAME_DEFAULT" 2>/dev/null || true ;;
    esac
    # sshd is installed but stays off until the owner enables it behind the PIN.
    systemctl disable --now sshd.service >/dev/null 2>&1 || true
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
    firewall-offline-cmd --set-default-zone=mde-tv >/dev/null 2>&1 || warn "could not set the default firewall zone"
    systemctl enable firewalld.service >/dev/null 2>&1 || true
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
