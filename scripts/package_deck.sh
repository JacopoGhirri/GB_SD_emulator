#!/usr/bin/env bash
# Build the Steam Deck package: release/gb-sdl-deck/ and release/gb-sdl-deck.tar.gz.
#
# Run it in WSL Ubuntu / Linux x86_64 (needs libsdl2-dev; nothing is built on the Deck).
# The binary links against this machine's glibc and the system SDL2; the Deck already
# runs a binary built this way (docs/STEAMDECK.md). The one binary, still named gb-sdl,
# plays Game Boy, Game Boy Color and Game Boy Advance games. No ROM, save or BIOS is ever
# included.
#
# usage: scripts/package_deck.sh [output-dir]      (default: release/gb-sdl-deck)
#        scripts/package_deck.sh --self-test       (prove the safety check refuses a planted
#                                                   .gba/.sav/BIOS file; builds nothing)
set -euo pipefail
cd "$(dirname "$0")/.."

# Safety net for CLAUDE.md section 10: list anything that looks like a game, a save, a save
# state or a BIOS dump. Prints the offending files; empty output means the folder is clean.
forbidden_files() {
    find "$1" -type f \( -iname '*.gb' -o -iname '*.gbc' -o -iname '*.gba' -o -iname '*.sav' \
        -o -iname '*.state*' -o -iname '*.bin' -o -iname '*.rtc' -o -iname '*bios*' \)
}

if [ "${1:-}" = "--self-test" ]; then
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    mkdir -p "$tmp/games"
    touch "$tmp/gb-sdl" "$tmp/run.sh" "$tmp/config.ini" "$tmp/README.txt" "$tmp/LICENSE"
    [ -z "$(forbidden_files "$tmp")" ] || { echo "self-test FAILED: clean package refused" >&2; exit 1; }
    for planted in games/game.gba games/Game.GBC saves/game.sav saves/game.state1 \
            gba_bios.bin BIOS.ROM saves/game.rtc; do
        mkdir -p "$tmp/$(dirname "$planted")"
        touch "$tmp/$planted"
        found=$(forbidden_files "$tmp")
        [ -n "$found" ] || { echo "self-test FAILED: planted $planted was not refused" >&2; exit 1; }
        echo "refused as expected: $planted"
        rm -f "$tmp/$planted"
    done
    echo "self-test passed: a clean package is accepted, every planted file is refused"
    exit 0
fi

OUT="${1:-release/gb-sdl-deck}"
TARGET_DIR="${CARGO_TARGET_DIR:-target}"

cargo build --release -p gb-sdl
BIN="$TARGET_DIR/release/gb-sdl"
[ -x "$BIN" ] || { echo "error: $BIN was not built" >&2; exit 1; }

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$BIN" "$OUT/gb-sdl"
strip "$OUT/gb-sdl" 2>/dev/null || true
cp scripts/package/run.sh "$OUT/run.sh"
cp scripts/package/README.txt "$OUT/README.txt"
cp crates/gb-sdl/config.example.ini "$OUT/config.ini"
mkdir -p "$OUT/games"   # empty on purpose: this is where the ROMs go
cp LICENSE "$OUT/LICENSE"
chmod +x "$OUT/gb-sdl" "$OUT/run.sh"

found=$(forbidden_files "$OUT")
if [ -n "$found" ]; then
    echo "error: the package contains a ROM, save, state or BIOS-looking file:" >&2
    echo "$found" >&2
    exit 1
fi

# Show what the binary needs at run time (SDL2 is expected; the rest is the base system).
echo "shared libraries needed by gb-sdl:"
ldd "$OUT/gb-sdl" | sed 's/^/  /'

# tar keeps the executable bits (zip from Windows would not).
tar -C "$(dirname "$OUT")" -czf "$OUT.tar.gz" "$(basename "$OUT")"
echo
echo "package:  $OUT/"
ls -l "$OUT" | sed 's/^/  /'
echo "archive:  $OUT.tar.gz ($(du -h "$OUT.tar.gz" | cut -f1))"
