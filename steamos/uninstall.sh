#!/bin/bash
# Removes the split-flick keyboard from ~/.local and its settings.
# Remember to remove the path from your games' Steam launch options as well.

set -u

PREFIX="${HOME}/.local"

if [[ -x "$PREFIX/bin/split-flick" ]]; then
    "$PREFIX/bin/split-flick" stop >/dev/null 2>&1
fi

# the hidden Steam shortcut of --block-steam-input, if it was registered
if [[ -f "$PREFIX/lib/split-flick/steam-input-block.py" ]]; then
    python3 "$PREFIX/lib/split-flick/steam-input-block.py" remove
fi

rm -f "$PREFIX/bin/split-flick"
rm -rf "$PREFIX/lib/split-flick"
rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/split-flick"
rm -f "${XDG_CONFIG_HOME:-$HOME/.config}/dconf/split_flick"
rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}/split-flick"
rm -rf "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/split-flick"

echo "split-flick has been removed."
echo "Remove '$PREFIX/bin/split-flick' from the Steam launch options of your games."
