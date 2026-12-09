#!/usr/bin/env bash
# W1117-W1119: identity, firewall and storage layout, run for real against a
# temp root with fake external commands. Needs no root and changes nothing.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fail=0
ok()  { echo "ok   - $*"; }
bad() { echo "FAIL - $*"; fail=1; }

T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
mkdir -p "$T/fakebin" "$T/root"
for c in btrfs snapper firewall-cmd; do
  printf '#!/bin/sh\necho "%s $*" >>"%s/calls.log"\nexit 0\n' "$c" "$T" >"$T/fakebin/$c"
  chmod +x "$T/fakebin/$c"
done
export PATH="$T/fakebin:$PATH"

run() {  # run <env...> -- <function>; sources the libs in a clean shell
  bash -c '
    set -euo pipefail
    MDE_ROOT="'"$ROOT"'"
    WS_LOG_FILE="'"$T"'/log"; WS_DRY_RUN=0
    source "$MDE_ROOT/install/lib/mde-common.sh"
    source "$MDE_ROOT/install/lib/core.sh"
    MDE_ROOT="'"$ROOT"'"
    source "$MDE_ROOT/install/lib/settop.sh"
    '"$1"'
  ' 2>&1
}

# --- W1117 identity
export SETTOP_ROOT="$T/root"
run settop_identity >/dev/null
grep -q '^VARIANT_ID=mde-leanback$' "$T/root/etc/mde-tv-release" && ok "mde-tv-release has VARIANT_ID" || bad "mde-tv-release missing VARIANT_ID"
grep -q '^NAME="MDE Leanback"$' "$T/root/etc/mde-tv-release" && ok "release names MDE Leanback" || bad "release name wrong"
grep -q 'maintenance console' "$T/root/etc/issue" && ok "/etc/issue banner" || bad "issue banner missing"
grep -q 'maintenance console' "$T/root/etc/motd" && ok "motd banner" || bad "motd missing"

# --- W1118 firewall zone + helper
run settop_firewall >/dev/null
z="$T/root/etc/firewalld/zones/mde-tv.xml"
python3 -I - "$z" <<'PYEOF' && ok "zone xml valid, only dhcpv6-client open" || bad "zone xml wrong"
import sys, xml.etree.ElementTree as ET
r = ET.parse(sys.argv[1]).getroot()
names = [s.get("name") for s in r.findall("service")]
assert r.tag == "zone" and names == ["dhcpv6-client"], names
assert not r.findall("port")
PYEOF
[[ -x "$T/root/usr/bin/mde-tv-firewall" ]] && ok "firewall helper installed" || bad "firewall helper missing"

fw="$ROOT/install/bin/mde-tv-firewall"
: >"$T/calls.log"
FIREWALL_CMD="$T/fakebin/firewall-cmd" "$fw" open kdeconnect && ok "helper opens kdeconnect" || bad "helper open failed"
grep -q -- '--zone=mde-tv --permanent --add-service=kdeconnect' "$T/calls.log" && grep -q -- '--zone=mde-tv --add-service=kdeconnect' "$T/calls.log" && ok "open is permanent and live" || bad "open calls wrong"
FIREWALL_CMD="$T/fakebin/firewall-cmd" "$fw" close kdeconnect && grep -q -- '--remove-service=kdeconnect' "$T/calls.log" && ok "helper closes kdeconnect" || bad "close failed"
if FIREWALL_CMD="$T/fakebin/firewall-cmd" "$fw" open telnet 2>/dev/null; then bad "disallowed service opened"; else ok "disallowed service refused"; fi
if FIREWALL_CMD="$T/fakebin/firewall-cmd" "$fw" open 2>/dev/null; then bad "missing args accepted"; else ok "bad usage refused"; fi

# --- W1119 storage layout
: >"$T/calls.log"
SETTOP_ROOT_FSTYPE=btrfs run settop_storage_layout >/dev/null
grep -q "btrfs subvolume create $T/root/var/lib/mde-media" "$T/calls.log" && ok "btrfs: media subvolume created" || bad "btrfs: no subvolume create"
grep -q "btrfs property set $T/root/var/lib/mde-media compression none" "$T/calls.log" && ok "btrfs: compression off" || bad "btrfs: compression not disabled"
grep -q 'snapper -c root create-config /' "$T/calls.log" && ok "btrfs: snapper root config" || bad "btrfs: no snapper config"
grep -q '^NUMBER_LIMIT="8"' "$T/root/etc/snapper/configs/root" && ok "snapper config applied" || bad "snapper config not applied"

rm -rf "$T/root/var" "$T/root/etc/snapper"; : >"$T/calls.log"
out="$(SETTOP_ROOT_FSTYPE=xfs run settop_storage_layout)"
[[ -d "$T/root/var/lib/mde-media" ]] && ok "non-btrfs: plain media directory" || bad "non-btrfs: no directory"
grep -q 'btrfs' "$T/calls.log" && bad "non-btrfs: btrfs was called" || ok "non-btrfs: btrfs untouched"
grep -q 'no snapshots or rollback' <<<"$out" && ok "non-btrfs: warns about rollback" || bad "non-btrfs: no warning"

# --- W1112 branding
run settop_install_branding >/dev/null
b="$T/root/usr/share/mde-tv/branding"
[[ -f "$b/wordmark.svg" && -f "$b/palette.toml" ]] && ok "branding sources installed" || bad "branding sources missing"
n="$(find "$b/png" -name '*.png' 2>/dev/null | wc -l)"
[[ "$n" == "20" ]] && ok "20 PNGs rendered (4 tiers x 5)" || bad "expected 20 PNGs, got $n"
for tier in 720 1080 1440 2160; do
  [[ -s "$b/png/wordmark-$tier.png" ]] && ok "wordmark-$tier.png" || bad "wordmark-$tier.png missing"
done
w="$(python3 -I -c "import struct,sys; d=open(sys.argv[1],'rb').read(24); print(struct.unpack('>II', d[16:24])[0])" "$b/png/wordmark-1080.png")"
[[ "$w" == "576" ]] && ok "wordmark-1080 is 576 px wide (30% of 1920)" || bad "wordmark-1080 width $w"

# --- W1115 Plymouth theme
run settop_install_plymouth >/dev/null
d="$T/root/usr/share/plymouth/themes/mde-tv"
for f in mde-tv.plymouth mde-tv.script wordmark.png pulse.png; do
  [[ -s "$d/$f" ]] && ok "plymouth $f installed" || bad "plymouth $f missing"
done
grep -q '^ModuleName=script$' "$d/mde-tv.plymouth" && ok "theme uses the script module" || bad "theme module wrong"
grep -q 'ScriptFile=/usr/share/plymouth/themes/mde-tv/mde-tv.script' "$d/mde-tv.plymouth" && ok "theme points at its script" || bad "theme script path wrong"
# Lint: balanced braces/parens, every Image("x") exists, update mode and messages handled.
cat >"$T/lint.py" <<'LINT'
import re, sys, os
src = open(sys.argv[1]).read()
code = re.sub(r"#.*", "", src)
code = re.sub(r'"[^"]*"', '""', code)
assert code.count("{") == code.count("}"), "braces"
assert code.count("(") == code.count(")"), "parens"
for name in re.findall(r'Image\("([^"]+)"\)', src):
    assert os.path.exists(os.path.join(sys.argv[2], name)), name
for needle in ("system-upgrade", "updates", "shutdown", "SetMessageFunction",
               "SetDisplayPasswordFunction", "SetBootProgressFunction"):
    assert needle in src, needle
LINT
python3 -I "$T/lint.py" "$d/mde-tv.script" "$d" && ok "script lint: balanced, assets exist" || bad "script lint failed"
grep -q '0.043, 0.051, 0.063' "$d/mde-tv.script" && ok "background is #0b0d10" || bad "background colour wrong"

# --- W1116 GRUB
mkdir -p "$T/root/etc/default"
printf 'GRUB_TIMEOUT=5\nGRUB_DEFAULT=saved\nGRUB_TERMINAL_OUTPUT="console"\n' >"$T/root/etc/default/grub"
run settop_install_grub >/dev/null; run settop_install_grub >/dev/null   # twice: must be idempotent
g="$T/root/etc/default/grub"
grep -qx 'GRUB_TIMEOUT_STYLE=hidden' "$g" && ok "grub: hidden menu" || bad "grub: not hidden"
grep -qx 'GRUB_TIMEOUT=0' "$g" && ok "grub: timeout 0" || bad "grub: timeout"
grep -qx 'GRUB_TERMINAL_OUTPUT="gfxterm"' "$g" && ok "grub: gfxterm output" || bad "grub: terminal output"
grep -qx 'GRUB_THEME="/boot/grub2/themes/mde-tv/theme.txt"' "$g" && ok "grub: theme set" || bad "grub: theme"
grep -qx 'GRUB_DEFAULT=saved' "$g" && ok "grub: unrelated settings kept" || bad "grub: clobbered GRUB_DEFAULT"
[[ "$(grep -c '^GRUB_TIMEOUT=' "$g")" == "1" && "$(grep -c '^GRUB_THEME=' "$g")" == "1" ]] && ok "grub: idempotent (no duplicate keys)" || bad "grub: duplicate keys"
[[ -s "$T/root/boot/grub2/themes/mde-tv/theme.txt" && -s "$T/root/boot/grub2/themes/mde-tv/wordmark.png" ]] && ok "grub: theme files installed" || bad "grub: theme files missing"
grep -q 'desktop-color: "#0b0d10"' "$T/root/boot/grub2/themes/mde-tv/theme.txt" && grep -q '#ff9a1f' "$T/root/boot/grub2/themes/mde-tv/theme.txt" && ok "grub: palette matches" || bad "grub: palette wrong"

# --- W1124b binaries
mkdir -p "$T/src"
for b in mde-comp mde-session mde-privileged mde-leanback neighbourhood-video neighbourhood-music; do printf '#!/bin/sh\n' >"$T/src/$b"; chmod +x "$T/src/$b"; done
SETTOP_BIN_SRC="$T/src" run settop_install_binaries >/dev/null
for b in mde-comp mde-session mde-privileged mde-leanback neighbourhood-video neighbourhood-music; do
  [[ -x "$T/root/usr/bin/$b" ]] && ok "binary $b installed" || bad "binary $b missing"
done
rm "$T/src/mde-leanback"
if SETTOP_BIN_SRC="$T/src" run settop_install_binaries >/dev/null 2>&1; then bad "missing mde-leanback did not stop the install"; else ok "missing required binary stops the install"; fi
rm "$T/src/neighbourhood-music"; touch "$T/src/mde-leanback"; chmod +x "$T/src/mde-leanback"
out="$(SETTOP_BIN_SRC="$T/src" run settop_install_binaries)" && grep -q 'neighbourhood-music not built' <<<"$out" && ok "missing app is only a warning" || bad "missing app handling wrong"
grep -q 'MDE_TV_PLYMOUTH=1' "$ROOT/install/bin/mde-settop-session" && ok "launcher enables the splash hand-off" || bad "launcher missing hand-off flag"
grep -q ' mde-leanback; do' "$ROOT/crates/scripts/install-bins.sh" && ok "install-bins.sh includes mde-leanback" || bad "install-bins.sh missing mde-leanback"

# --- W1174 KDE Connect unit
run settop_install_kdeconnect >/dev/null
u="$T/root/usr/lib/systemd/user/mde-kdeconnectd.service"
[[ -s "$u" ]] && ok "kdeconnect user unit installed" || bad "kdeconnect unit missing"
grep -q '^Environment=QT_QPA_PLATFORM=offscreen$' "$u" && ok "daemon runs on Qt offscreen (no display needed)" || bad "offscreen platform not set"
grep -q '^BusName=org.kde.kdeconnect$' "$u" && grep -q '^Type=dbus$' "$u" && ok "unit waits for the D-Bus name" || bad "unit type/bus name wrong"
grep -q '^NoNewPrivileges=yes$' "$u" && ok "unit cannot gain privileges" || bad "no hardening"
grep -q '^ConditionUser=leanback$' "$u" && ok "only the appliance user runs the daemon (not root)" || bad "unit not limited to the appliance user"
grep -q '@USER@' "$u" && bad "placeholder left in the unit" || ok "no placeholder left in the unit"
if SETTOP_USER='x
Exec=evil' run settop_install_kdeconnect >/dev/null 2>&1; then bad "an unsafe user name went into the unit"; else ok "an unsafe user name is refused for the unit"; fi
[[ "$(readlink "$T/root/etc/systemd/user/default.target.wants/mde-kdeconnectd.service")" == "/usr/lib/systemd/user/mde-kdeconnectd.service" ]] && ok "unit enabled for every user session" || bad "unit not enabled"
grep -q 'kdeconnectd' <<<"$(bash -c 'source "'"$ROOT"'/install/lib/mde-common.sh"; source "'"$ROOT"'/install/lib/settop.sh"; settop_all_pkgs')" && ok "kdeconnectd is in the package list" || bad "kdeconnectd not in the list"

# --- yt-dlp is installed on the appliance (YouTube search/playback need it)
grep -qw 'yt-dlp' <<<"$(bash -c 'source "'"$ROOT"'/install/lib/mde-common.sh"; source "'"$ROOT"'/install/lib/settop.sh"; settop_all_pkgs')" && ok "yt-dlp is in the package list" || bad "yt-dlp missing from the package list"

# --- a JavaScript runtime is installed: without one yt-dlp cannot play YouTube (found on the real box)
grep -qw 'nodejs' <<<"$(bash -c 'source "'"$ROOT"'/install/lib/mde-common.sh"; source "'"$ROOT"'/install/lib/settop.sh"; settop_all_pkgs')" && ok "nodejs is in the package list (yt-dlp needs a JS runtime)" || bad "nodejs missing from the package list"

# --- W1186 media cache service unit
run settop_install_mediacache >/dev/null
mu="$T/root/usr/lib/systemd/user/mde-mediacached.service"
grep -q '^ConditionUser=leanback$' "$mu" && ok "mediacache unit runs for the appliance user only" || bad "mediacache ConditionUser wrong"
! grep -q '@USER@' "$mu" && ok "no placeholder left in the mediacache unit" || bad "placeholder left"
grep -q '^ReadWritePaths=/var/lib/mde-media$' "$mu" && grep -q '^ProtectSystem=strict$' "$mu" && ok "it can write only the cache volume" || bad "mediacache sandbox wrong"
[[ "$(readlink "$T/root/etc/systemd/user/default.target.wants/mde-mediacached.service")" == "/usr/lib/systemd/user/mde-mediacached.service" ]] && ok "mediacache unit enabled for user sessions" || bad "mediacache unit not enabled"
if SETTOP_USER='x"); evil(' run settop_install_mediacache >/dev/null 2>&1; then bad "an unsafe user name went into the mediacache unit"; else ok "an unsafe user name is refused for the mediacache unit"; fi
grep -q 'mde-mediacached' <<<"$(bash -c 'source "'"$ROOT"'/install/lib/mde-common.sh"; source "'"$ROOT"'/install/lib/settop.sh"; echo "${SETTOP_BINS_APPS[*]}"')" && ok "the daemon is among the installed binaries" || bad "daemon not in the binary list"

# --- between-media clips: nature library tools and the first-boot service
run settop_install_nature >/dev/null
nu="$T/root/usr/lib/systemd/system/mde-nature-fetch.service"
[[ -x "$T/root/usr/bin/mde-fetch-nature" && -x "$T/root/usr/bin/mde-make-idents" ]] && ok "nature fetch and ident tools installed" || bad "nature tools missing"
grep -q '^ConditionPathExists=!/var/lib/mde-media/nature/index.json$' "$nu" && ok "the nature service runs only until a library exists" || bad "nature service not conditional"
[[ -L "$T/root/etc/systemd/system/multi-user.target.wants/mde-nature-fetch.service" ]] && ok "nature service enabled" || bad "nature service not enabled"
[[ -f "$T/root/etc/mde-tv/nature.env" ]] && ok "optional key file seeded" || bad "nature.env missing"
[[ -f "$T/root/usr/share/mde-tv/music/Pacific_Drift.mp3" ]] && ok "music bed track installed" || bad "music bed track missing"

# --- remote receivers' hidraw access (the colour buttons of some receivers arrive only as raw HID reports)
run settop_install_udev >/dev/null
ur="$T/root/etc/udev/rules.d/70-mde-tv-remote.rules"
[[ -f "$ur" ]] && ok "the remote-receiver udev rule is installed" || bad "udev rule missing"
grep -q 'GROUP="input", MODE="0660"' "$ur" && ok "group input may read the receiver" || bad "udev rule has the wrong group or mode"
! grep -v '^#' "$ur" | grep -q 'KERNEL=="hidraw\*"' && ! grep -v '^#' "$ur" | grep -qi 'keyboard\|mouse' && ok "the rule matches remote receivers by name, not every hidraw node" || bad "the udev rule is too broad"
grep -c 'ATTRS{product}' "$ur" | grep -q '^3$' && ok "every rule line is limited by the USB product name" || bad "a rule line is not limited by name"

# --- ~/.config created by the seeding step is handed to the user (kdeconnectd could not store its key on the real box)
seed() {  # seed <home-exists-config:0|1>
  local H="$T/seedhome$1"; rm -rf "$H"; mkdir -p "$H"; [[ "$1" == 1 ]] && mkdir -p "$H/.config"
  : >"$T/chown.log"
  printf '#!/bin/sh\necho "chown $*" >>"%s/chown.log"\n' "$T" >"$T/fakebin/chown"; chmod +x "$T/fakebin/chown"
  printf '#!/bin/sh\necho "leanback:x:1001:1001::%s:/bin/bash"\n' "$H" >"$T/fakebin/getent"; chmod +x "$T/fakebin/getent"
  bash -c 'info(){ :; }; is_dry_run(){ return 1; }; '"$(sed -n '/^mde_seed_user() {/,/^}/p' "$ROOT/install.sh")"'; mde_seed_user leanback'
  rm -f "$T/fakebin/chown" "$T/fakebin/getent"
  grep -c "chown leanback:leanback $H/.config\$" "$T/chown.log" || true
}
[[ "$(seed 0)" == 1 ]] && ok ".config the installer created is handed to the user" || bad ".config left root-owned"
[[ "$(seed 1)" == 0 ]] && ok "an existing .config is not touched" || bad "an existing .config was chowned"

# --- W1197 fast boot: wait-online is masked, in a temp root, and dry-run changes nothing
run settop_fast_boot >/dev/null
[[ "$(readlink "$T/root/etc/systemd/system/NetworkManager-wait-online.service")" == "/dev/null" ]] && ok "NetworkManager-wait-online is masked" || bad "wait-online not masked"
run settop_fast_boot >/dev/null && ok "masking twice is harmless" || bad "second masking failed"
T2="$(mktemp -d)"; out="$(SETTOP_ROOT="$T2" run 'WS_DRY_RUN=1; settop_fast_boot')"
if grep -q 'DRY-RUN: mask' <<<"$out" && [[ ! -e "$T2/etc" ]]; then ok "dry run reports and writes nothing"; else bad "dry run wrote or stayed silent: $out"; fi

# --- W1149 polkit action + rule
run settop_install_polkit >/dev/null
pol="$T/root/usr/share/polkit-1/actions/org.mde.tv.policy"; rl="$T/root/etc/polkit-1/rules.d/50-mde-tv.rules"
cat >"$T/polkit-check.py" <<'PYX'
import sys, xml.etree.ElementTree as ET
r = ET.parse(sys.argv[1]).getroot()
a = r.find("action")
assert a.get("id") == "org.mde.tv.admin"
d = a.find("defaults")
assert d.find("allow_any").text == "no" and d.find("allow_inactive").text == "no"
assert d.find("allow_active").text == "auth_admin_keep", "everyone else must authenticate"
ann = {x.get("key"): x.text for x in a.findall("annotate")}
assert ann["org.freedesktop.policykit.exec.path"] == "/usr/bin/mde-privileged"
PYX
python3 -I "$T/polkit-check.py" "$pol" && ok "polkit policy: one action, only the active session may ask, others must authenticate" || bad "polkit policy wrong"
grep -q 'subject.user == "leanback"' "$rl" && grep -q 'subject.local' "$rl" && grep -q 'subject.active' "$rl" && ok "rule limits it to leanback's active local session" || bad "rule not limited"
grep -q '@USER@' "$rl" && bad "placeholder left in the rule" || ok "no placeholder left in the rule"
[[ "$(grep -c 'polkit.Result.YES' "$rl")" == "1" ]] && ok "the rule grants exactly one thing" || bad "rule grants more than one thing"
if SETTOP_USER='x"); evil(' run settop_install_polkit >/dev/null 2>&1; then bad "an unsafe user name was accepted"; else ok "an unsafe user name is refused"; fi

# --- Plymouth keeps the splash until the compositor draws
run settop_install_plymouth_retain >/dev/null
dropin="$T/root/etc/systemd/system/plymouth-quit.service.d/10-mde-tv.conf"
grep -q '^ExecStart=-/usr/bin/plymouth quit --retain-splash$' "$dropin" && ok "plymouth-quit keeps the last splash frame" || bad "retain-splash drop-in missing"
[[ "$(grep -c '^ExecStart=$' "$dropin")" == "1" ]] && ok "the drop-in clears the original ExecStart first" || bad "original ExecStart not cleared"

exit "$fail"
