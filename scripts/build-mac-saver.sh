#!/bin/sh
# Portions copyright (c) 2026 kay-dutch, from matrixdreams-scr (after NoSignal), MIT.
# Build AlienAquarium.saver, the macOS screen saver bundle.
#
#   scripts/build-mac-saver.sh            # arm64 or x86_64, whatever this Mac is
#   scripts/build-mac-saver.sh universal  # both, needs: rustup target add x86_64-apple-darwin aarch64-apple-darwin
#   scripts/build-mac-saver.sh install    # build, then copy to ~/Library/Screen Savers
#
# The result is dist/AlienAquarium.saver.  It is ad-hoc signed; for distribution
# outside your own machines sign it with a Developer ID and notarize it.
set -eu
cd "$(dirname "$0")/.."

# ALIEN_AQUARIUM_PROFILE=dev gives a quick unoptimised build for trying things.
PROFILE=${ALIEN_AQUARIUM_PROFILE:-dist}
DIR=$PROFILE
[ "$PROFILE" = dev ] && DIR=debug
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
OUT="dist/AlienAquarium.saver"
LIB=libfluoddity_saver.dylib

mode=${1:-native}
case "$mode" in
  universal)
    cargo build --profile "$PROFILE" -p fluoddity-saver --target aarch64-apple-darwin
    cargo build --profile "$PROFILE" -p fluoddity-saver --target x86_64-apple-darwin
    mkdir -p "target/$DIR"
    lipo -create -output "target/$DIR/$LIB" \
      "target/aarch64-apple-darwin/$DIR/$LIB" \
      "target/x86_64-apple-darwin/$DIR/$LIB"
    ;;
  native|install)
    cargo build --profile "$PROFILE" -p fluoddity-saver
    ;;
  *)
    echo "usage: $0 [native|universal|install]" >&2
    exit 2
    ;;
esac

rm -rf "$OUT"
mkdir -p "$OUT/Contents/MacOS" "$OUT/Contents/Resources"
sed "s/@VERSION@/$VERSION/g" crates/fluoddity-saver/Info.plist > "$OUT/Contents/Info.plist"
cp "target/$DIR/$LIB" "$OUT/Contents/MacOS/AlienAquarium"
install_name_tool -id "@executable_path/../MacOS/AlienAquarium" "$OUT/Contents/MacOS/AlienAquarium" 2>/dev/null || true
# The picture System Settings shows in its screen saver chooser (without it,
# a generic spiral): FlowerJellies in an animal palette (--dump --preset
# FlowerJellies --palette animal --palette-seed 3 --seconds 60 --size 960x620
# --texel 1 --no-subtitles --framing off, cropped to 45:29 round the middle),
# in the sizes and format of Apple's template: thumbnail.png 90x58 and
# thumbnail@2x.png 180x116, RGB without alpha, plus the same pair joined into
# a HiDPI thumbnail.tiff as Aerial ships it.  The chooser
# (WallpaperLegacyExtension) loads it with NSBundle imageForResource:"thumbnail"
# once and caches the tile for good (see the install step below).
cp assets/saver/thumbnail.png "assets/saver/thumbnail@2x.png" "$OUT/Contents/Resources/"
tiffutil -cathidpicheck assets/saver/thumbnail.png "assets/saver/thumbnail@2x.png" \
  -out "$OUT/Contents/Resources/thumbnail.tiff" 2>/dev/null
# The licences travel with the bundle (MIT; NOTICE credits Fluoddity-Web and
# the captions' font).
cp LICENSE NOTICE "$OUT/Contents/Resources/"
printf 'BNDL????' > "$OUT/Contents/PkgInfo"
codesign --force --sign - --timestamp=none "$OUT"
echo "built $OUT ($(lipo -archs "$OUT/Contents/MacOS/AlienAquarium"))"

if [ "$mode" = install ]; then
  DEST="$HOME/Library/Screen Savers"
  mkdir -p "$DEST"
  rm -rf "$DEST/AlienAquarium.saver"
  cp -R "$OUT" "$DEST/"
  echo "installed to $DEST/AlienAquarium.saver"
  # The chooser caches each saver's tile once, as
  # sha256("<bundle path>-<its name>").png, and never reads the bundle again: an
  # install from before a new thumbnail keeps the old tile.  Drop our tile so
  # the next look at the list makes a new one.  The extension is left
  # running: stopping it under an open System Settings left an empty dark
  # tile that WallpaperAgent kept.
  cache="$(getconf DARWIN_USER_CACHE_DIR)com.apple.wallpaper.extension.legacy/com.apple.wallpaper.legacy.thumbnails"
  # The name is the bundle's or its executable's: clear the tile under either.
  for name in "Alien Aquarium" AlienAquarium; do
    key="$(printf '%s' "$DEST/AlienAquarium.saver-$name" | shasum -a 256 | cut -d' ' -f1)"
    if [ -n "$key" ] && [ -f "$cache/$key.png" ]; then
      rm -f -- "$cache/$key.png"
      echo "cleared the chooser's cached tile; quit and reopen System Settings to see the new one"
    fi
  done
  # A running legacyScreenSaver keeps the bundle it loaded until it ends, and
  # there can be several: one started before this install goes on drawing the
  # old version (and ignores settings it does not know).  End them so the next
  # start loads this one, but only when this script is run by hand at a
  # terminal (whoever types is not watching the saver; run unattended, it
  # could end the saver on the screen of someone watching it), and not
  # under an open System Settings (see above).  Matched by path: the name is
  # longer than the 16 characters pgrep sees.
  if pgrep -qf '/legacyScreenSaver( |$)'; then
    if pgrep -xq "System Settings"; then
      echo "System Settings is open, so the running saver processes were left alone;"
      echo "quit it, then: killall legacyScreenSaver"
    elif [ -t 0 ]; then
      killall legacyScreenSaver 2>/dev/null || true
      echo "ended the running legacyScreenSaver processes: the next start loads this build"
    else
      echo "Not run from a terminal, so the running saver processes were left alone"
      echo "(one may be on screen); when it is not: killall legacyScreenSaver"
    fi
  fi
  echo "Open System Settings > Wallpaper > Screen Saver and pick Alien Aquarium."
  echo "Logs: ~/Library/Containers/com.apple.ScreenSaver.Engine.legacyScreenSaver/Data/Library/Logs/AlienAquarium/saver.log"
fi
