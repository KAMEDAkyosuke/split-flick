#!/bin/bash
# Builds Mozc's conversion server and command-line helper (mozc_emacs_helper,
# which the split-flick keyboard converts with) in an Arch Linux container
# (podman) and installs them into the given directory.
#
#   build-mozc.sh DEST_DIR
#
# The source, the Bazel cache and the container image (about 2 GB in total)
# are removed afterwards.
#
# mozc/split-flick.patch, next to this script, is applied first: it makes
# Mozc suggest the next words right after a commit (as on phones) and lets
# the helper commit such a suggestion (SubmitCandidate).

set -euo pipefail

readonly MOZC_COMMIT="022575cac15d137e593cda8899f9aeeaecde8c90"
readonly IMAGE="docker.io/library/archlinux:latest"

dest="${1:?usage: build-mozc.sh DEST_DIR}"
patch="$(dirname "$(readlink -f "$0")")/mozc/split-flick.patch"
[[ -f "$patch" ]] || { echo "missing: $patch" >&2; exit 1; }
work="${XDG_CACHE_HOME:-$HOME/.cache}/split-flick/mozc-build"

command -v podman >/dev/null || { echo "podman is not available" >&2; exit 1; }

had_image=0
podman image exists "$IMAGE" && had_image=1

cleanup() {
    # Bazel leaves read-only files owned by the container's root.
    podman unshare rm -rf "$work" 2>/dev/null || rm -rf "$work"
    ((had_image)) || podman rmi -f "$IMAGE" >/dev/null 2>&1 || true
}
trap cleanup EXIT

rm -rf "$work"
mkdir -p "$work/src" "$work/bazel-cache" "$work/out"
git -C "$work/src" init -q
git -C "$work/src" fetch -q --depth 1 https://github.com/google/mozc.git "$MOZC_COMMIT"
git -C "$work/src" checkout -q FETCH_HEAD
git -C "$work/src" apply "$patch"

log="$(dirname "$work")/mozc-build.log"
if ! podman run --rm \
    -v "$work:/work" \
    -v "$work/bazel-cache:/root/.cache/bazel" \
    "$IMAGE" \
    bash -euo pipefail -c '
        pacman -Syu --noconfirm --needed base-devel git python bazelisk ibus glib2 qt6-base
        cd /work/src/src
        bazelisk build --config oss_linux --config release_build \
            //server:mozc_server //unix/emacs:mozc_emacs_helper
        install -m755 bazel-bin/server/mozc_server /work/out/mozc_server
        install -m755 bazel-bin/unix/emacs/mozc_emacs_helper /work/out/mozc_emacs_helper
        install -m644 /work/src/LICENSE /work/out/LICENSE
    ' >"$log" 2>&1; then
    tail -n 20 "$log" >&2
    echo "Full log: $log" >&2
    exit 1
fi

# The container's glibc/libstdc++ may be newer than SteamOS's.
for f in "$work/out/mozc_server" "$work/out/mozc_emacs_helper"; do
    if ! out=$(/usr/lib/ld-linux-x86-64.so.2 --list "$f" 2>&1) \
        || grep -qE 'not found|version .* not found' <<<"$out"; then
        echo "$f does not run on this system:" >&2
        echo "$out" >&2
        exit 1
    fi
done

mkdir -p "$dest"
install -m755 "$work/out/mozc_server" "$work/out/mozc_emacs_helper" "$dest/"
install -m644 "$work/out/LICENSE" "$dest/LICENSE"
# install.sh rebuilds Mozc when this changes.
echo "$MOZC_COMMIT $(sha256sum "$patch" | cut -c1-16)" >"$dest/VERSION"
