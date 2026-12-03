#!/usr/bin/env bash
# Headless cutover smoke tests for the Rust MDE platform.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

# --settop           fast source-tree checks for the MDE TV (Settop_Box) profile (W1120)
# --settop --installed  the same, plus checks of a machine that has the profile installed
if [[ "${1:-}" == "--settop" ]]; then
  MDE="$(cd "$ROOT/.." && pwd)"
  fail=0
  ok()  { echo "ok   - $*"; }
  bad() { echo "FAIL - $*"; fail=1; }
  chk() { local msg="$1"; shift; if "$@" >/dev/null 2>&1; then ok "$msg"; else bad "$msg"; fi; }

  echo "== settop: installer tests =="
  "$MDE/install/tests/settop-profile.sh" >/dev/null && ok "settop-profile.sh" || bad "settop-profile.sh"
  "$MDE/install/tests/settop-system.sh" >/dev/null && ok "settop-system.sh" || bad "settop-system.sh"

  echo "== settop: source tree =="
  chk "session file" test -f "$MDE/data/wayland-sessions/mde-settop.desktop"
  chk "launcher" test -x "$MDE/install/bin/mde-settop-session"
  chk "firewall zone" test -f "$MDE/data/mde-tv/firewalld/mde-tv.xml"
  chk "snapper config" test -f "$MDE/data/mde-tv/snapper/root.conf"
  # No desktop package may be in the profile (the installer test checks the list too).
  chk "no desktop packages in SETTOP list" bash -c \
    "source '$MDE/install/lib/mde-common.sh'; source '$MDE/install/lib/settop.sh'; ! settop_all_pkgs | grep -x -E 'firefox|Thunar|terminator|vlc|cage|gcc'"

  if [[ "${2:-}" == "--installed" ]]; then
    echo "== settop: installed machine =="
    chk "session entry installed" test -f /usr/share/wayland-sessions/mde-settop.desktop
    chk "launcher installed" test -x /usr/bin/mde-settop-session
    chk "greetd autologin to leanback" grep -q 'user = "leanback"' /etc/greetd/config.toml
    chk "mde-tv-release present" grep -q 'VARIANT_ID=mde-tv' /etc/mde-tv-release
    if [[ "${SETTOP_SAFE_REMOTE:-0}" == "1" ]]; then
      echo "skip - firewall zone and sshd checks (SETTOP_SAFE_REMOTE=1: left alone on purpose)"
    else
      chk "default firewall zone is mde-tv" bash -c '[[ "$(firewall-cmd --get-default-zone)" == "mde-tv" ]]'
      chk "sshd is not enabled" bash -c '! systemctl is-enabled --quiet sshd.service'
    fi
    # Every installed binary must find all its shared libraries (a clean machine lacks what the build machine had).
    for b in mde-comp mde-session mde-privileged mde-leanback neighbourhood-video neighbourhood-music; do
      chk "$b has all shared libraries" bash -c "! ldd /usr/bin/$b 2>&1 | grep -q 'not found'"
    done
    chk "Plymouth default is mde-tv" bash -c '[[ "$(plymouth-set-default-theme)" == "mde-tv" ]]'
    chk "Plymouth theme is in the initramfs" bash -c 'lsinitrd 2>/dev/null | grep -q mde-tv'
    chk "media directory exists" test -d /var/lib/mde-media
    chk "no desktop apps installed" bash -c '! rpm -q firefox Thunar terminator >/dev/null 2>&1'
  fi
  if [[ "$fail" == "0" ]]; then echo "SETTOP SMOKE OK"; else echo "SETTOP SMOKE FAILED"; fi
  exit "$fail"
fi
TARGET="${CARGO_TARGET_DIR:-$ROOT/target-user}"
export CARGO_TARGET_DIR="$TARGET"

cd "$ROOT"
echo "== cargo test (foundation) =="
cargo test -p mde-config -p mde-theme -p mde-comp
cargo test -p mde-shell --bins

echo "== EQ oracle (Audio EQ Cookbook ±0.5 dB) =="
cargo test -p mde-media-core --lib --features gst -- oracle_peaking_matches_cookbook_within_half_db

echo "== release build =="
cargo build --release \
  -p mde-comp -p mde-shell -p mde-control -p mde-session \
  -p mde-privileged -p mde-neighbourhood -p mde-greeter

BIN="$TARGET/release"
echo "== selftests =="
out="$("$BIN/mde-comp" selftest)"
echo "$out"
echo "$out" | grep -q '"ok":true'
out="$("$BIN/mde-privileged" selftest)"
echo "$out"
echo "$out" | grep -q '"ok":true'
out="$("$BIN/mde-comp" greeter)"
echo "$out"
echo "$out" | grep -q '"ready":true'
out="$("$BIN/mde-lock" --selftest)"
echo "$out"
echo "$out" | grep -q '"ok":true'
echo "$out" | grep -q 'pam-login'

echo "== config round-trip =="
TMP="$(mktemp -d)"
export XDG_CONFIG_HOME="$TMP"
# Always isolate runtime so smoke never steals a live session socket/DRM seat.
export XDG_RUNTIME_DIR="$TMP/run"
mkdir -p "$XDG_RUNTIME_DIR" "$TMP/mde"
cat >"$TMP/mde/config.toml" <<'EOF'
schema = 1
active_profile = "default"

[profiles.default]
display_name = "Smoke"

[profiles.default.session]
xwayland = false

[profiles.default.compositor]
layout = "tabs"
server_tab_strip = true

[[profiles.default.displays.profiles]]
name = "laptop"

[[profiles.default.displays.profiles.outputs]]
name = "eDP-1"
enabled = true
mode = "1920x1080"
scale = 1.25
EOF
"$BIN/mde-comp" outputs >/dev/null

echo "== ctl against control-plane =="
"$BIN/mde-comp" --ctl-only >/tmp/mde-comp-session.log 2>&1 &
comp_pid=$!
trap 'kill "$comp_pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 50); do
  [[ -S "$XDG_RUNTIME_DIR/mde-comp.sock" ]] && break
  sleep 0.05
done
"$BIN/mde-comp" ctl tab-add 1 Firefox firefox >/dev/null
out="$("$BIN/mde-comp" ctl apply-profile laptop)"
echo "$out"
echo "$out" | grep -q '"ok": true\|"ok":true'
echo "$out" | grep -q '"applied"'
"$BIN/mde-comp" ctl tabs | grep -q Firefox
kill "$comp_pid" 2>/dev/null || true
wait "$comp_pid" 2>/dev/null || true
trap - EXIT
echo ok

echo "== token gate (theme crate) =="
./scripts/check-tokens.sh --theme

echo "SMOKE OK"
