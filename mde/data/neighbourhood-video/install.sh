#!/usr/bin/env bash
# Install Neighbourhood Video (binary + desktop entry). Mirrors Neighbourhood Music's installer.
# The stylesheet is compiled into the binary, so there is no data file to copy.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
DATA="$(cd "$(dirname "$0")" && pwd)"
PREFIX="${PREFIX:-/usr}"
BIN=neighbourhood-video

TARGET_DIR="$ROOT/mde/crates/target"
if [[ ! -d "$TARGET_DIR/release" ]] || [[ ! -w "$TARGET_DIR/release" ]]; then
  TARGET_DIR="$ROOT/mde/crates/target-user"
fi
if [[ -x "$ROOT/mde/crates/target-user/release/$BIN" ]]; then
  TARGET_DIR="$ROOT/mde/crates/target-user"
elif [[ -x "$ROOT/mde/crates/target/release/$BIN" ]]; then
  TARGET_DIR="$ROOT/mde/crates/target"
fi

echo "Building Neighbourhood Video…"
( cd "$ROOT/mde/crates" && CARGO_TARGET_DIR="$TARGET_DIR" cargo build --release -p mde-video )

install_prefix() {
  local prefix="$1" bin_dir="$1/bin"
  if [[ ! -d "$bin_dir" ]] && ! mkdir -p "$bin_dir" 2>/dev/null; then
    echo "Skipping $prefix (not writable)"; return 0
  fi
  if [[ ! -w "$bin_dir" ]]; then
    echo "Skipping $prefix (not writable)"; return 0
  fi
  install -D -m 0755 "$TARGET_DIR/release/$BIN" "$bin_dir/$BIN"
  # Lean Back typography (W835): Selawik, Microsoft's open Segoe UI-compatible face (SIL OFL).
  local fonts_src="$ROOT/mde/assets/fonts/Selawik"
  if [[ -d "$fonts_src" ]]; then
    mkdir -p "$prefix/share/fonts/mde/Selawik" 2>/dev/null \
      && cp -a "$fonts_src/." "$prefix/share/fonts/mde/Selawik/" 2>/dev/null \
      && { command -v fc-cache >/dev/null 2>&1 && fc-cache -f "$prefix/share/fonts/mde" 2>/dev/null || true; }
  fi
  # Cameras: IBM Plex Mono, the technical face for instrument-style screens.
  local mono_src="$ROOT/mde/assets/fonts/IBMPlexMonoGF"
  if [[ -d "$mono_src" ]]; then
    mkdir -p "$prefix/share/fonts/mde/IBMPlexMonoGF" 2>/dev/null \
      && cp -a "$mono_src/." "$prefix/share/fonts/mde/IBMPlexMonoGF/" 2>/dev/null \
      && { command -v fc-cache >/dev/null 2>&1 && fc-cache -f "$prefix/share/fonts/mde" 2>/dev/null || true; }
  fi
  # WNY Now (the Cameras screen): JetBrains Mono (data), Rubik (hero numerals), Inter (prose). All SIL OFL;
  # each directory carries its OFL.txt, which is copied with it.
  local fam
  for fam in JetBrainsMonoNF Rubik Inter; do
    local fam_src="$ROOT/mde/assets/fonts/$fam"
    if [[ -d "$fam_src" ]]; then
      mkdir -p "$prefix/share/fonts/mde/$fam" 2>/dev/null \
        && cp -a "$fam_src/." "$prefix/share/fonts/mde/$fam/" 2>/dev/null \
        && { command -v fc-cache >/dev/null 2>&1 && fc-cache -f "$prefix/share/fonts/mde" 2>/dev/null || true; }
    fi
  done
  # Cameras: Font-GIS map icons (SIL OFL font, CC BY icons: the licence texts and NOTICE go with it).
  local gis_src="$ROOT/mde/assets/fonts/FontGIS"
  if [[ -d "$gis_src" ]]; then
    mkdir -p "$prefix/share/fonts/mde/FontGIS" 2>/dev/null \
      && cp -a "$gis_src/." "$prefix/share/fonts/mde/FontGIS/" 2>/dev/null \
      && { command -v fc-cache >/dev/null 2>&1 && fc-cache -f "$prefix/share/fonts/mde" 2>/dev/null || true; }
  fi
  # Cameras: Font Awesome Free (the aircraft symbol; SIL OFL font, CC BY icons: licence and NOTICE go with it).
  local fa_src="$ROOT/mde/assets/fonts/FontAwesomeFree"
  if [[ -d "$fa_src" ]]; then
    mkdir -p "$prefix/share/fonts/mde/FontAwesomeFree" 2>/dev/null \
      && cp -a "$fa_src/." "$prefix/share/fonts/mde/FontAwesomeFree/" 2>/dev/null \
      && { command -v fc-cache >/dev/null 2>&1 && fc-cache -f "$prefix/share/fonts/mde" 2>/dev/null || true; }
  fi
  local tmp; tmp="$(mktemp)"
  sed -e "/--leanback/!s|^Exec=.*|Exec=$bin_dir/$BIN|" -e "s|^TryExec=.*|TryExec=$bin_dir/$BIN|" \
      "$DATA/neighbourhood-video.desktop" >"$tmp"
  install -D -m 0644 "$tmp" "$prefix/share/applications/neighbourhood-video.desktop"
  rm -f "$tmp"
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$prefix/share/applications" 2>/dev/null || true
  echo "Installed $BIN → $bin_dir/$BIN"
}

# ~/.local/bin is ahead of /usr/bin on PATH, so keep both copies identical.
install_prefix "$PREFIX"
if [[ "$PREFIX" == /usr && -n "${SUDO_USER:-}" ]]; then
  user_home="$(getent passwd "$SUDO_USER" | cut -d: -f6)"
  [[ -n "$user_home" ]] && install_prefix "$user_home/.local"
elif [[ "$PREFIX" != /usr ]]; then
  install_prefix /usr
fi
echo "Release artifact: $TARGET_DIR/release/$BIN"
