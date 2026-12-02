#!/usr/bin/env bash
# W1113: Settop_Box profile checks. Dry-run only; touches nothing on the machine.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fail=0
ok()  { echo "ok   - $*"; }
bad() { echo "FAIL - $*"; fail=1; }

# 1. The package list never contains a forbidden desktop package.
out="$(bash -c '
  set -euo pipefail
  MDE_ROOT="'"$ROOT"'"
  source "$MDE_ROOT/install/lib/mde-common.sh"
  source "$MDE_ROOT/install/lib/settop.sh"
  settop_all_pkgs | sort > /tmp/settop-pkgs.$$
  printf "%s\n" "${SETTOP_FORBIDDEN_PKGS[@]}" | sort > /tmp/settop-bad.$$
  comm -12 /tmp/settop-pkgs.$$ /tmp/settop-bad.$$
  rm -f /tmp/settop-pkgs.$$ /tmp/settop-bad.$$
')"
[[ -z "$out" ]] && ok "no forbidden package in SETTOP list" || bad "forbidden packages in list: $out"

# 2. Required pieces are present.
pk="$(bash -c 'source "'"$ROOT"'/install/lib/mde-common.sh"; source "'"$ROOT"'/install/lib/settop.sh"; settop_all_pkgs')"
for p in intel-media-driver libcec v4l-utils pipewire wireplumber bluez firewalld openssh-server btrfs-progs snapper plymouth-plugin-script seatd greetd; do
  grep -qx "$p" <<<"$pk" && ok "list has $p" || bad "list missing $p"
done

# 3. Dry-run with the profile succeeds and reports the profile.
log="$("$ROOT/install.sh" --dry-run --profile=Settop_Box 2>&1)" || bad "dry-run exited non-zero"
grep -q "profile=Settop_Box" <<<"$log" && ok "dry-run reports profile" || bad "dry-run did not report profile"
grep -q "Settop_Box package set" <<<"$log" && ok "dry-run prints the package set" || bad "dry-run missing package set"
grep -q "install Rust platform helpers" <<<"$log" && bad "desktop helpers would be installed" || ok "desktop helpers skipped"

# 4. An unknown profile is rejected.
if "$ROOT/install.sh" --dry-run --profile=bogus >/dev/null 2>&1; then bad "bogus profile accepted"; else ok "bogus profile rejected"; fi

# 5. W1114: session entry, launcher and autologin config.
grep -q '^Exec=mde-settop-session$' "$ROOT/data/wayland-sessions/mde-settop.desktop" && ok "session Exec is mde-settop-session" || bad "session Exec wrong"
grep -q '^Name=MDE TV$' "$ROOT/data/wayland-sessions/mde-settop.desktop" && ok "session is named MDE TV" || bad "session name wrong"
[[ -x "$ROOT/install/bin/mde-settop-session" ]] && ok "launcher is executable" || bad "launcher not executable"
grep -q 'MDE_SESSION_PROFILE=settop' "$ROOT/install/bin/mde-settop-session" && ok "launcher sets the settop profile" || bad "launcher missing profile"
grep -q '\[initial_session\]' <<<"$log" && ok "dry-run shows greetd autologin" || bad "no initial_session in dry-run"
grep -q 'user = "leanback"' <<<"$log" && ok "autologin user is leanback" || bad "autologin user wrong"
grep -q 'cage' <<<"$(grep -A12 'initial_session' <<<"$log")" && bad "graphical greeter in settop config" || ok "no cage greeter in settop config"
if command -v desktop-file-validate >/dev/null 2>&1; then
  # DesktopNames is the standard Wayland-session key; the validator flags it
  # (mde.desktop too), so only other complaints count.
  other="$(desktop-file-validate "$ROOT/data/wayland-sessions/mde-settop.desktop" 2>&1 | grep -v 'DesktopNames' || true)"
  [[ -z "$other" ]] && ok "desktop file validates (DesktopNames aside)" || bad "desktop file invalid: $other"
fi
# The workstation dry-run is untouched by the settop work.
"$ROOT/install.sh" --dry-run --profile=workstation >/dev/null 2>&1 && ok "workstation dry-run still succeeds" || bad "workstation dry-run broke"

exit "$fail"
