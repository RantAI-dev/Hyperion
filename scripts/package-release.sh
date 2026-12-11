#!/usr/bin/env bash
# Packs one release archive in the layout scripts/install.sh and the release image expect:
#
#   hyperion-<target>/bin/hyperion
#   hyperion-<target>/share/hyperion/web      the built web app (web/dist)
#   hyperion-<target>/share/hyperion/embed    the built embed bundle (packages/embed/dist)
#   hyperion-<target>/LICENSE, README.md
#
# usage: scripts/package-release.sh <target> <path to the hyperion binary> <output directory>
# Build the web app and the embed bundle first. The release workflow runs this once per target.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

[ $# -eq 3 ] || { echo "usage: scripts/package-release.sh <target> <binary> <out-dir>" >&2; exit 2; }
target="$1"; binary="$2"; out="$3"
[ -x "$binary" ] || { echo "package: $binary is not an executable" >&2; exit 1; }
[ -f web/dist/index.html ] || { echo "package: build the web app first (cd web && bun run build)" >&2; exit 1; }
[ -f packages/embed/dist/hyperion.js ] || { echo "package: build the embed bundle first (cd packages/embed && bun run build)" >&2; exit 1; }

name="hyperion-$target"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name/bin" "$stage/$name/share/hyperion" "$out"
cp "$binary" "$stage/$name/bin/hyperion"
chmod 755 "$stage/$name/bin/hyperion"
cp -R web/dist "$stage/$name/share/hyperion/web"
cp -R packages/embed/dist "$stage/$name/share/hyperion/embed"
cp LICENSE README.md "$stage/$name/"
tar -C "$stage" -czf "$out/$name.tar.gz" "$name"
echo "package: $out/$name.tar.gz"
