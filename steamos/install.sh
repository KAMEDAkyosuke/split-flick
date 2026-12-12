#!/bin/bash
# Installs the split-flick keyboard into ~/.local.
#
#   curl -fsSL https://raw.githubusercontent.com/KAMEDAkyosuke/split-flick/main/steamos/install.sh | bash
#   or, from a checkout:  ./install.sh

set -euo pipefail

REPO_RAW="https://raw.githubusercontent.com/KAMEDAkyosuke/split-flick/main/steamos"
PREFIX="${HOME}/.local"
# Paths in this folder; files under lib/ are installed into lib/split-flick/.
FILES=(
    "bin/split-flick"
    "lib/commit-engine.py"
    "lib/split-flick.py"
    "lib/controller.py"
    "lib/mozc_client.py"
    "lib/build-mozc.sh"
    "lib/mozc/mozc-helper-wrapper"
)

missing=()
for f in /usr/bin/ibus-daemon /usr/lib/ibus/ibus-x11 /usr/bin/ibus /usr/bin/dbus-run-session; do
    [[ -x "$f" ]] || missing+=("$f")
done
python3 -c 'import gi; gi.require_version("IBus", "1.0"); gi.require_version("Gtk", "3.0")' 2>/dev/null \
    || missing+=("python3 IBus/GTK bindings")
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

for f in "${FILES[@]}"; do
    mkdir -p "$tmp/$(dirname "$f")"
    if [[ -n "$src_dir" && -f "$src_dir/$f" ]]; then
        cp "$src_dir/$f" "$tmp/$f"
    else
        curl -fsSL "$REPO_RAW/$f" -o "$tmp/$f"
    fi
done
for f in "${FILES[@]}"; do
    mode=755
    [[ "$f" == */controller.py || "$f" == */mozc_client.py ]] && mode=644
    dest="$f"
    [[ "$f" == lib/* ]] && dest="lib/split-flick/${f#lib/}"
    install -D -m "$mode" "$tmp/$f" "$PREFIX/$dest"
done

TARGET="$PREFIX/bin/split-flick"
echo "Installed: $TARGET ($("$TARGET" version))"

# The keyboard converts kana to kanji with Mozc, built here. Without it the
# keyboard still types kana, letters and symbols.
LIB="$PREFIX/lib/split-flick"
MOZC_DIR="$LIB/mozc"
want="$(sed -n 's/^readonly MOZC_COMMIT="\(.*\)"$/\1/p' "$LIB/build-mozc.sh")"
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

echo
echo "Add this to the game's Steam launch options (Properties > General):"
echo
echo "    $TARGET %command%"
echo
echo "If the launch options already contain %command%, put the path right before it."
