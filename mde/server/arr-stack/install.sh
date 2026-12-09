#!/usr/bin/env bash
# MDE media management stack (EPIC-SERIES W1320/W1321): Sonarr, Radarr, Prowlarr and NZBGet in one Podman pod on the
# household media server, wired to each other and to Jellyfin's library folders.
#
#   install.sh survey          read-only: what runs, Jellyfin's library paths, disk, podman version, ports. Changes nothing.
#   install.sh apply           install the pod (Quadlet on podman >= 5, generated systemd units on podman 4), open ports, start.
#   install.sh wire            after first start: root folders, NZBGet as download client, Prowlarr -> Sonarr/Radarr sync.
#   install.sh status          install the read-only health/update report the Leanback clients show (port 8099).
#   install.sh client-config   print the arr.json every Leanback box needs (contains API keys: handle as a secret).
#
# The Back End Stack is Jellyfin + Airsonic (already running, watched read-only: this script never recreates, moves or restarts them)
# plus the four containers in the 'arr' pod above.
#
# Run as root on the server. Settings (override in the environment):
#   CONFIG_ROOT=/srv/arr   TZ=(server's)   PUID/PGID=(owner of the media folders)   DATA_ROOT=(common parent of the libraries)
#   TV_DIR / MOVIE_DIR=(found from Jellyfin)   PUBLIC_HOST=(this server's LAN address, for the client config)
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
CONFIG_ROOT="${CONFIG_ROOT:-/srv/arr}"
STATE="$CONFIG_ROOT/.stack.env"
say() { printf '\033[1;33m==>\033[0m %s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

[ "$(id -u)" = 0 ] || die "run as root"
command -v podman >/dev/null || die "podman is not installed"

podman_major() { podman version --format '{{.Client.Version}}' 2>/dev/null | cut -d. -f1; }

# --- Jellyfin library discovery -------------------------------------------------------------------------------------
# Jellyfin keeps each library's folders in <config>/root/default/<Library>/options.xml (<PathInfo><Path>...).
# In a container those are container paths: map them back through the container's mounts.
jellyfin_container() { podman ps -a --format '{{.Names}} {{.Image}}' | awk 'tolower($0) ~ /jellyfin/ {print $1; exit}'; }

host_path() { # container path -> host path, using the jellyfin container's mounts
  local c="$1" p="$2"
  podman inspect "$c" --format '{{range .Mounts}}{{.Source}}|{{.Destination}}{{"\n"}}{{end}}' |
    awk -F'|' -v p="$p" 'length($2)>0 && index(p,$2)==1 && length($2)>best {best=length($2); out=$1 substr(p, length($2)+1)} END{print out}'
}

library_paths() { # prints "<collection type>\t<host path>" for every Jellyfin library folder
  local c roots f type
  c="$(jellyfin_container)"
  if [ -n "$c" ]; then
    roots="$(podman inspect "$c" --format '{{range .Mounts}}{{.Source}}{{"\n"}}{{end}}')"
  else
    roots="/var/lib/jellyfin /etc/jellyfin"
  fi
  for r in $roots; do
    find "$r" -maxdepth 6 -path '*root/default/*/options.xml' 2>/dev/null
  done | sort -u | while read -r f; do
    type="$(ls "$(dirname "$f")" | sed -n 's/\.collection$//p' | head -1)"
    grep -o '<Path>[^<]*</Path>' "$f" | sed 's/<\/\?Path>//g' | while read -r p; do
      if [ -n "$c" ]; then hp="$(host_path "$c" "$p")"; else hp="$p"; fi
      printf '%s\t%s\n' "${type:-unknown}" "${hp:-$p (not mapped)}"
    done
  done
}

common_parent() { # longest common directory of the arguments
  local a="$1"; shift
  for b in "$@"; do
    while [ "$a" != / ] && [ "$b" != "$a" ] && [ "${b#"$a"/}" = "$b" ]; do a="$(dirname "$a")"; done
  done
  printf '%s\n' "$a"
}

survey() {
  say "Host"
  hostnamectl 2>/dev/null | sed -n 's/^ *\(Operating System\|Kernel\|Static hostname\): /  \1: /p' || cat /etc/os-release | head -2
  say "Podman $(podman version --format '{{.Client.Version}}')  (Quadlet pods need >= 5)"
  say "Containers"
  podman ps -a --format '  {{.Names}}\t{{.Image}}\t{{.Status}}\t{{.Ports}}'
  podman pod ps --format '  pod {{.Name}}\t{{.Status}}' 2>/dev/null || true
  say "Jellyfin library folders (type, host path)"
  library_paths | sed 's/^/  /' || true
  say "Disk"
  df -h -x tmpfs -x devtmpfs -x overlay | sed 's/^/  /'
  say "Ports 8989 7878 9696 6789 already in use?"
  ss -ltnH 2>/dev/null | awk '{print $4}' | grep -E ':(8989|7878|9696|6789)$' | sed 's/^/  in use: /' || echo "  all free"
  say "Firewall"
  if systemctl is-active -q firewalld; then echo "  firewalld active, zone $(firewall-cmd --get-default-zone)"; else echo "  firewalld not active"; fi
  say "SELinux: $(getenforce 2>/dev/null || echo unknown)"
  [ -f "$STATE" ] && { say "Existing stack settings ($STATE)"; sed 's/^/  /' "$STATE"; }
  echo; echo "Nothing was changed."
}

decide() { # work out paths and ids, remember them in $STATE
  local tv mv
  tv="${TV_DIR:-$(library_paths | awk -F'\t' '$1=="tvshows" && !f {print $2; f=1}')}"
  mv="${MOVIE_DIR:-$(library_paths | awk -F'\t' '$1=="movies" && !f {print $2; f=1}')}"
  [ -d "$tv" ] || die "could not find Jellyfin's TV folder; set TV_DIR=/path"
  [ -d "$mv" ] || die "could not find Jellyfin's Movies folder; set MOVIE_DIR=/path"
  local data="${DATA_ROOT:-$(common_parent "$tv" "$mv")}"
  [ "$data" = / ] && die "TV ($tv) and Movies ($mv) share no parent folder; set DATA_ROOT"
  # Hardlinks / instant moves need downloads on the same filesystem as the library.
  [ "$(stat -c %d "$tv")" = "$(stat -c %d "$data")" ] || say "warning: $tv is on another filesystem than $data: imports will copy"
  local puid="${PUID:-$(stat -c %u "$tv")}" pgid="${PGID:-$(stat -c %g "$tv")}"
  [ "$pgid" = 0 ] && pgid="$puid"   # group 0 (root) as a container group is asking for trouble; the owner can write regardless
  local tz="${TZ:-$(timedatectl show -p Timezone --value 2>/dev/null || echo UTC)}"
  # Match how Jellyfin's media is labelled: never relabel a big shared library (that is slow and can lock others out).
  local label="rw"
  if [ "$(getenforce 2>/dev/null)" = Enforcing ]; then
    label="z"
    if [ -n "$(jellyfin_container)" ] && podman inspect "$(jellyfin_container)" --format '{{.HostConfig.SecurityOpt}}' | grep -q 'label=disable'; then label="rw"; fi
  fi
  mkdir -p "$CONFIG_ROOT"
  cat > "$STATE" <<EOF
TV_DIR=$tv
MOVIE_DIR=$mv
DATA_ROOT=$data
PUID=$puid
PGID=$pgid
TZ=$tz
DATA_LABEL=$label
EOF
  chmod 600 "$STATE"
}

render() { # $1 = template file -> stdout with the @VARS@ filled
  # shellcheck disable=SC1090
  . "$STATE"
  sed -e "s|@CONFIG_ROOT@|$CONFIG_ROOT|g" -e "s|@DATA_ROOT@|$DATA_ROOT|g" -e "s|@PUID@|$PUID|g" -e "s|@PGID@|$PGID|g" \
      -e "s|@TZ@|$TZ|g" -e "s|@DATA_LABEL@|$DATA_LABEL|g" "$1"
}

apply() {
  decide
  # shellcheck disable=SC1090
  . "$STATE"
  say "Library: TV $TV_DIR, Movies $MOVIE_DIR, shared data root $DATA_ROOT (uid $PUID gid $PGID, label $DATA_LABEL)"
  for s in sonarr radarr prowlarr nzbget; do install -d -o "$PUID" -g "$PGID" "$CONFIG_ROOT/$s"; done
  install -d -o "$PUID" -g "$PGID" -m 2775 "$DATA_ROOT/usenet" "$DATA_ROOT/usenet/incomplete" "$DATA_ROOT/usenet/complete" \
    "$DATA_ROOT/usenet/complete/tv" "$DATA_ROOT/usenet/complete/movies"
  if [ "$(podman_major)" -ge 5 ]; then
    say "Installing Quadlet units in /etc/containers/systemd"
    install -d /etc/containers/systemd
    render "$HERE/quadlet/arr.pod" > /etc/containers/systemd/arr.pod
    for s in sonarr radarr prowlarr nzbget; do render "$HERE/quadlet/$s.container" > "/etc/containers/systemd/$s.container"; done
    systemctl daemon-reload
    systemctl start arr-pod.service
    for s in sonarr radarr prowlarr nzbget; do systemctl start "$s.service"; done
  else
    say "Podman $(podman version --format '{{.Client.Version}}') has no Quadlet pods: creating the pod and generating systemd units"
    podman pod exists arr || podman pod create --name arr -p 8989:8989 -p 7878:7878 -p 9696:9696 -p 6789:6789
    for s in sonarr radarr prowlarr nzbget; do
      podman container exists "$s" && continue
      local port; case $s in sonarr) port=8989;; radarr) port=7878;; prowlarr) port=9696;; nzbget) port=6789;; esac
      local datav=(); [ "$s" != prowlarr ] && datav=(-v "$DATA_ROOT:/data:$DATA_LABEL")
      podman create --name "$s" --pod arr --label io.containers.autoupdate=registry \
        -e PUID="$PUID" -e PGID="$PGID" -e TZ="$TZ" -e UMASK=002 -v "$CONFIG_ROOT/$s:/config:Z" "${datav[@]}" \
        --health-cmd "curl -fsS http://localhost:$port/$( [ $s = nzbget ] || echo ping) -o /dev/null" --health-interval 60s \
        "lscr.io/linuxserver/$s:latest"
    done
    (cd /etc/systemd/system && podman generate systemd --new --files --name arr >/dev/null)
    systemctl daemon-reload
    systemctl enable --now pod-arr.service
  fi
  systemctl enable --now podman-auto-update.timer 2>/dev/null || true
  if systemctl is-active -q firewalld; then
    say "Opening 8989 7878 9696 6789/tcp in firewalld"
    for p in 8989 7878 9696 6789; do firewall-cmd -q --permanent --add-port=$p/tcp; done
    firewall-cmd -q --reload
  fi
  say "Started. Give the apps a minute to write their config, then run: $0 wire"
}

unit_for() { if [ -f "/etc/systemd/system/$1.service" ]; then echo "$1.service"; else echo "container-$1.service"; fi; }

api_key() { sed -n 's:.*<ApiKey>\(.*\)</ApiKey>.*:\1:p' "$CONFIG_ROOT/$1/config.xml" 2>/dev/null; }

call() { # call <app> <port> <api-version> <method> <path> [json]
  local key; key="$(api_key "$1")"; [ -n "$key" ] || die "$1 has no API key yet (is it running?)"
  curl -fsS -X "$4" -H "X-Api-Key: $key" -H 'Content-Type: application/json' "http://localhost:$2/api/$3$5" ${6:+--data "$6"}
}

wire() {
  # shellcheck disable=SC1090
  . "$STATE"
  local tvc="/data${TV_DIR#"$DATA_ROOT"}" mvc="/data${MOVIE_DIR#"$DATA_ROOT"}"
  local nzb_user=mde nzb_pass
  nzb_pass="$(sed -n 's/^ControlPassword=//p' "$CONFIG_ROOT/nzbget/nzbget.conf" 2>/dev/null)"
  if [ -z "$nzb_pass" ] || [ "$nzb_pass" = tegbzn6789 ]; then
    nzb_pass="$(head -c 18 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 20)"
    say "NZBGet: replacing the default login, folders under /data/usenet, categories tv and movies"
    systemctl stop "$(unit_for nzbget)"
    sed -i -e "s/^ControlUsername=.*/ControlUsername=$nzb_user/" -e "s/^ControlPassword=.*/ControlPassword=$nzb_pass/" \
      -e 's|^MainDir=.*|MainDir=/data/usenet|' -e 's|^DestDir=.*|DestDir=${MainDir}/complete|' -e 's|^InterDir=.*|InterDir=${MainDir}/incomplete|' \
      -e 's|^Category1.Name=.*|Category1.Name=movies|' -e 's|^Category2.Name=.*|Category2.Name=tv|' \
      "$CONFIG_ROOT/nzbget/nzbget.conf"
    systemctl start "$(unit_for nzbget)"
  fi
  nzb_user="$(sed -n 's/^ControlUsername=//p' "$CONFIG_ROOT/nzbget/nzbget.conf")"
  for app in sonarr:8989:"$tvc":tv radarr:7878:"$mvc":movies; do
    IFS=: read -r name port root cat <<<"$app"
    say "$name: root folder $root, NZBGet download client (category $cat)"
    call "$name" "$port" v3 GET /rootfolder | grep -q "\"path\": *\"$root\"" || call "$name" "$port" v3 POST /rootfolder "{\"path\":\"$root\"}" >/dev/null
    local field; [ "$name" = sonarr ] && field=tvCategory || field=movieCategory
    call "$name" "$port" v3 GET /downloadclient | grep -q '"implementation": *"Nzbget"' ||
      call "$name" "$port" v3 POST /downloadclient "{\"enable\":true,\"protocol\":\"usenet\",\"priority\":1,\"name\":\"NZBGet\",\"implementation\":\"Nzbget\",\"configContract\":\"NzbgetSettings\",\"fields\":[{\"name\":\"host\",\"value\":\"localhost\"},{\"name\":\"port\",\"value\":6789},{\"name\":\"username\",\"value\":\"$nzb_user\"},{\"name\":\"password\",\"value\":\"$nzb_pass\"},{\"name\":\"$field\",\"value\":\"$cat\"}]}" >/dev/null
  done
  say "Prowlarr: syncing indexers to Sonarr and Radarr"
  for app in Sonarr:8989:sonarr Radarr:7878:radarr; do
    IFS=: read -r impl port name <<<"$app"
    call prowlarr 9696 v1 GET /applications | grep -q "\"implementation\": *\"$impl\"" ||
      call prowlarr 9696 v1 POST /applications "{\"name\":\"$impl\",\"syncLevel\":\"fullSync\",\"implementation\":\"$impl\",\"configContract\":\"${impl}Settings\",\"fields\":[{\"name\":\"prowlarrUrl\",\"value\":\"http://localhost:9696\"},{\"name\":\"baseUrl\",\"value\":\"http://localhost:$port\"},{\"name\":\"apiKey\",\"value\":\"$(api_key "$name")\"}]}" >/dev/null
  done
  say "Wired. Still needed from the owner: Usenet provider login (NZBGet > Settings > News-servers) and indexers in Prowlarr."
}

# Host port a running container publishes for one of its container ports (empty when none). Read-only.
published_port() { # <name-pattern> <container port>
  local c; c="$(podman ps --format '{{.Names}} {{.Image}}' | awk -v p="$1" 'tolower($0) ~ p && !f {print $1; f=1}')"
  [ -n "$c" ] && podman port "$c" "$2/tcp" 2>/dev/null | head -1 | sed 's/.*://'
}

port_or() { local p; p="$(published_port "$2" "$3")"; echo "${p:-$1}"; }  # host-network containers publish nothing: use their default

client_config() {
  # shellcheck disable=SC1090
  . "$STATE"
  local host="${PUBLIC_HOST:-$(hostname -I | awk '{print $1}')}"
  local tvc="/data${TV_DIR#"$DATA_ROOT"}" mvc="/data${MOVIE_DIR#"$DATA_ROOT"}"
  cat <<EOF
{
  "sonarr":   { "url": "http://$host:8989", "api_key": "$(api_key sonarr)" },
  "radarr":   { "url": "http://$host:7878", "api_key": "$(api_key radarr)" },
  "prowlarr": { "url": "http://$host:9696", "api_key": "$(api_key prowlarr)" },
  "status":   { "url": "http://$host:8099" },
  "jellyfin": { "url": "http://$host:$(port_or 8096 jellyfin 8096)" },
  "airsonic": { "url": "http://$host:$(port_or 4040 "airsonic|subsonic|navidrome" 4040)" },
  "nzbget":   { "url": "http://$host:6789", "user": "$(sed -n 's/^ControlUsername=//p' "$CONFIG_ROOT/nzbget/nzbget.conf")", "password": "$(sed -n 's/^ControlPassword=//p' "$CONFIG_ROOT/nzbget/nzbget.conf")" },
  "tv_root": "$tvc",
  "movie_root": "$mvc",
  "quality_profile_id": 1
}
EOF
}

# Read-only health/update report for the clients (port 8099): a timer collects, a socket serves one JSON file. Touches no container.
status_install() {
  install -m 755 "$HERE/status/mde-backend-status" /usr/local/bin/mde-backend-status
  install -m 755 "$HERE/status/mde-backend-status-serve" /usr/local/bin/mde-backend-status-serve
  for u in mde-backend-status-collect.service mde-backend-status-collect.timer mde-backend-status.socket mde-backend-status@.service; do
    install -m 644 "$HERE/status/$u" "/etc/systemd/system/$u"
  done
  install -m 755 "$HERE/maint/mde-backend-maint" /usr/local/bin/mde-backend-maint
  for u in mde-backend-maint@.service mde-backend-maint-resume.service; do install -m 644 "$HERE/maint/$u" "/etc/systemd/system/$u"; done
  mkdir -p /var/lib/mde-backend /etc/mde-backend
  install -m 755 "$HERE/maint/mde-backend-maint-schedule" /usr/local/bin/mde-backend-maint-schedule
  for u in mde-backend-maint-schedule.service mde-backend-maint-schedule.timer; do install -m 644 "$HERE/maint/$u" "/etc/systemd/system/$u"; done
  install -m 755 "$HERE/maint/mde-backend-maint-api" /usr/local/bin/mde-backend-maint-api
  for u in mde-backend-maint-api.socket mde-backend-maint-api@.service; do install -m 644 "$HERE/maint/$u" "/etc/systemd/system/$u"; done
  # Shared token the TVs send (X-Api-Key); created once, copy it into each TV's arr.json as "maint".
  [ -s /etc/mde-backend/maint.token ] || { umask 077; head -c 24 /dev/urandom | base64 | tr -d '/+=' > /etc/mde-backend/maint.token; }
  systemctl daemon-reload
  systemctl enable mde-backend-maint-resume.service
  systemctl enable --now mde-backend-maint-schedule.timer  # harmless until /etc/mde-backend/schedule exists
  systemctl start mde-backend-status-collect.service
  systemctl enable --now mde-backend-status-collect.timer mde-backend-status.socket mde-backend-maint-api.socket
  if systemctl is-active -q firewalld; then firewall-cmd -q --permanent --add-port=8099/tcp --add-port=8098/tcp && firewall-cmd -q --reload; fi
  say "Status is served on port 8099"
}

case "${1:-survey}" in
  status) status_install ;;
  survey) survey ;;
  apply) apply ;;
  wire) wire ;;
  client-config) client_config ;;
  *) die "usage: $0 survey|apply|wire|client-config|status" ;;
esac
