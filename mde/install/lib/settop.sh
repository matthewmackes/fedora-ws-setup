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
