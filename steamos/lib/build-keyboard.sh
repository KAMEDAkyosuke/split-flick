#!/bin/bash
# Builds the keyboard (split-flick-keyboard) and the engine that commits its
# text into games (split-flick-commit-engine), both in Rust, from their
# sources in a Rust container (podman) into static programs, and installs
# them into the given directory.
#
#   build-keyboard.sh SRC_DIR DEST_DIR
#
# SRC_DIR is the keyboard/ folder. The container image (about 1 GB) is removed
# afterwards unless it was already there; downloaded crates are kept in
# ~/.cache/split-flick/cargo for the next build.
set -euo pipefail

readonly IMAGE="docker.io/library/rust:alpine"

src="$(cd "${1:?usage: build-keyboard.sh SRC_DIR DEST_DIR}" && pwd)"
dest="${2:?usage: build-keyboard.sh SRC_DIR DEST_DIR}"
cache="${XDG_CACHE_HOME:-$HOME/.cache}/split-flick"
work="$cache/keyboard-build"

command -v podman >/dev/null || { echo "podman is not available" >&2; exit 1; }
had_image=0
podman image exists "$IMAGE" && had_image=1
cleanup() {
    rm -rf "$work"
    ((had_image)) || podman rmi -f "$IMAGE" >/dev/null 2>&1 || true
}
trap cleanup EXIT

rm -rf "$work"
mkdir -p "$work/src" "$work/target" "$cache/cargo"
cp -R "$src/." "$work/src/"
rm -rf "$work/src/target"

log="$cache/keyboard-build.log"
if ! podman run --rm \
    -v "$work/src:/src:ro" \
    -v "$work/target:/target" \
    -v "$cache/cargo:/usr/local/cargo/registry" \
    -e CARGO_TARGET_DIR=/target \
    -w /src \
    "$IMAGE" \
    cargo build --release --locked >"$log" 2>&1; then
    tail -n 20 "$log" >&2
    echo "Full log: $log" >&2
    exit 1
fi
mkdir -p "$dest"
install -m755 "$work/target/release/split-flick-keyboard" \
    "$work/target/release/split-flick-commit-engine" "$dest/"
