#!/bin/bash
# Installs the split-flick keyboard into ~/.local.
#
#   curl -fsSL https://raw.githubusercontent.com/KAMEDAkyosuke/split-flick/main/steamos/install.sh | bash
#   or, from a checkout:  ./install.sh
#
# With --block-steam-input (experimental) it also registers a hidden Steam
# shortcut whose controller layout binds nothing, for games that read the
# controller through Steam Input (see the README); this restarts Steam.
#   curl -fsSL .../install.sh | bash -s -- --block-steam-input

set -euo pipefail

block_steam_input=false
for arg in "$@"; do
    case "$arg" in
        --block-steam-input) block_steam_input=true ;;
        *) echo "usage: install.sh [--block-steam-input]" >&2; exit 2 ;;
    esac
done

REPO_RAW="https://raw.githubusercontent.com/KAMEDAkyosuke/split-flick/main/steamos"
PREFIX="${HOME}/.local"
# Paths in this folder; files under lib/ are installed into lib/split-flick/.
FILES=(
    "bin/split-flick"
    "lib/build-keyboard.sh"
    "lib/build-mozc.sh"
    "lib/steam-input-block.py"
    "lib/mozc/mozc-helper-wrapper"
    "lib/mozc/split-flick.patch"
)
# The keyboard's sources, built here into lib/split-flick/split-flick-keyboard.
KEYBOARD_FILES=(
    "keyboard/Cargo.toml"
    "keyboard/Cargo.lock"
    "keyboard/src/controller.rs"
    "keyboard/src/keyboard.rs"
    "keyboard/src/keys.rs"
    "keyboard/src/main.rs"
    "keyboard/src/mozc.rs"
    "keyboard/src/render.rs"
    "keyboard/src/system.rs"
    "keyboard/src/x11.rs"
    "keyboard/src/bin/split-flick-commit-engine.rs"
)

missing=()
for f in /usr/bin/ibus-daemon /usr/lib/ibus/ibus-x11 /usr/bin/ibus /usr/bin/dbus-run-session; do
    [[ -x "$f" ]] || missing+=("$f")
done
command -v podman >/dev/null || missing+=("podman")
if ((${#missing[@]})); then
    echo "split-flick: required components are missing: ${missing[*]}" >&2
    echo "This tool relies on the ibus packages shipped with SteamOS." >&2
    exit 1
fi

# Use the files next to this script only when it runs from a checkout, not
# when piped from curl (the current directory could contain anything).
src_dir=""
if [[ -n "${BASH_SOURCE[0]:-}" && -f "${BASH_SOURCE[0]}" ]]; then
    src_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
fi
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

for f in "${FILES[@]}" "${KEYBOARD_FILES[@]}"; do
    mkdir -p "$tmp/$(dirname "$f")"
    if [[ -n "$src_dir" && -f "$src_dir/$f" ]]; then
        cp "$src_dir/$f" "$tmp/$f"
    else
        curl -fsSL "$REPO_RAW/$f" -o "$tmp/$f"
    fi
done
for f in "${FILES[@]}"; do
    dest="$f"
    [[ "$f" == lib/* ]] && dest="lib/split-flick/${f#lib/}"
    install -D -m 755 "$tmp/$f" "$PREFIX/$dest"
done
LIB="$PREFIX/lib/split-flick"
# the Python keyboard and engine of earlier versions
rm -rf "$LIB/split-flick.py" "$LIB/controller.py" "$LIB/mozc_client.py" "$LIB/commit-engine.py" \
    "$LIB/__pycache__"

# The keyboard and the engine are built only when their sources changed.
want="$(cd "$tmp" && sha256sum "${KEYBOARD_FILES[@]}" | sha256sum | cut -d" " -f1)"
if [[ -x "$LIB/split-flick-keyboard" && "$(cat "$LIB/KEYBOARD_VERSION" 2>/dev/null)" == "$want" ]]; then
    echo "The keyboard is up to date."
else
    echo "Building the keyboard and its engine. This takes a few minutes and downloads about 1 GB (removed afterwards)."
    if ! "$LIB/build-keyboard.sh" "$tmp/keyboard" "$LIB"; then
        echo "split-flick: the keyboard could not be built." >&2
        exit 1
    fi
    echo "$want" >"$LIB/KEYBOARD_VERSION"
fi

TARGET="$PREFIX/bin/split-flick"
echo "Installed: $TARGET ($("$TARGET" version))"

# The keyboard converts kana to kanji with Mozc, built here. Without it the
# keyboard still types kana, letters and symbols.
MOZC_DIR="$LIB/mozc"
want="$(sed -n 's/^readonly MOZC_COMMIT="\(.*\)"$/\1/p' "$LIB/build-mozc.sh") $(sha256sum "$LIB/mozc/split-flick.patch" | cut -c1-16)"
if [[ -x "$MOZC_DIR/mozc_server" && -x "$MOZC_DIR/mozc_emacs_helper" \
      && "$(cat "$MOZC_DIR/VERSION" 2>/dev/null)" == "$want" ]]; then
    echo "Mozc is up to date."
else
    echo
    echo "Building Mozc. This takes several minutes and downloads about 2 GB (removed afterwards)."
    if "$LIB/build-mozc.sh" "$MOZC_DIR"; then
        echo "Mozc is ready."
    else
        echo "Mozc could not be built; the keyboard will not convert to kanji." >&2
    fi
fi

if $block_steam_input; then
    echo
    python3 "$LIB/steam-input-block.py" add
fi

echo
echo "Add this to the game's Steam launch options (Properties > General):"
echo
echo "    $TARGET %command%"
echo
echo "If the launch options already contain %command%, put the path right before it."
