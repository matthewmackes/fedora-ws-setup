#!/usr/bin/env bash
# Render the MDE TV brand PNGs for each screen tier (W1112).
#   render.sh <out-dir>
# Wordmark width is 30 % of the screen width; the mark is 96 px at 720p, scaled by height.
# Uses rsvg-convert (librsvg2-tools, installed by the Settop_Box profile); falls back to
# ImageMagick for development machines.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
render() {  # render <svg> <width> <png>
  if command -v rsvg-convert >/dev/null 2>&1; then
    rsvg-convert --width "$2" --keep-aspect-ratio "$1" -o "$3"
  elif command -v magick >/dev/null 2>&1; then
    magick -background none -density 600 "$1" -resize "$2"x "$3"
  elif command -v convert >/dev/null 2>&1; then
    convert -background none -density 600 "$1" -resize "$2"x "$3"
  else
    echo "no SVG renderer (install librsvg2-tools)" >&2; exit 1
  fi
}

# render.sh --one <svg> <width> <png>   render a single file
if [[ "${1:-}" == "--one" ]]; then
  render "$2" "$3" "$4"
  exit 0
fi

OUT="${1:?usage: render.sh <out-dir> | --one <svg> <width> <png>}"
mkdir -p "$OUT"

# tier: screen height, wordmark width, mark size
for t in "720 384 96" "1080 576 144" "1440 768 192" "2160 1152 288"; do
  set -- $t
  for v in wordmark wordmark-mono wordmark-hc; do
    render "$HERE/$v.svg" "$2" "$OUT/$v-$1.png"
  done
  for v in mark mark-mono; do
    render "$HERE/$v.svg" "$3" "$OUT/$v-$1.png"
  done
done
echo "rendered $(ls "$OUT" | wc -l) files to $OUT"
