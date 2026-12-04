#!/bin/sh
# Regenerate the pictures the README shows, from an archive in ./out (run `julienne hunt` and
# `julienne strip` first). Wallpapers come straight from julienne (JPEG by file extension); the
# sheet and the strip are downsized with sips, so this script is for macOS.
#
#   tools/pictures.sh 8 15 24 53 55 63     # six tile numbers of out/archive.json to show
set -e
cd "$(dirname "$0")/.."
J="cargo run --release --quiet --"
mkdir -p docs/img
sips -s format jpeg -s formatOptions 80 -Z 1800 out/sheet.png --out docs/img/sheet.jpg >/dev/null   # before any cull
sips -s format jpeg -s formatOptions 85 -Z 1800 out/v0-strip.png --out docs/img/v0-strip.jpg >/dev/null
for n in "$@"; do
  recipe=$(ls out/wallpapers/$(printf %02d "$n")-*.json)
  $J render "$recipe" -o "docs/img/tile-$(printf %02d "$n").jpg" --size 1152x745
done
$J explore --archive out/archive.json --svg docs/img/explorer.svg --cells 140x44
# b, then to the fifth tile of the seventh row, then Enter: the explorer after flying into a frame
$J explore --archive out/archive.json --svg docs/img/explorer-tile.svg --cells 140x44 --keys "bjjjjjjllll
"
ls -la docs/img
