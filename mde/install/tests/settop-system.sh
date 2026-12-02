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
grep -q '^VARIANT_ID=mde-tv$' "$T/root/etc/mde-tv-release" && ok "mde-tv-release has VARIANT_ID" || bad "mde-tv-release missing VARIANT_ID"
grep -q '^NAME="MDE TV"$' "$T/root/etc/mde-tv-release" && ok "release names MDE TV" || bad "release name wrong"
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

exit "$fail"
