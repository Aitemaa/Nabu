#!/usr/bin/env bash
# Packs the built program: package.sh <nabu> <output folder>
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
program="$(realpath "$1")"
mkdir -p "$2"
out="$(realpath "$2")"
version="$("$program" --version | cut -d' ' -f2)"
name="nabu-$version-linux-x64"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

cd "$root"
for file in LICENSE THIRD-PARTY-LICENSES.txt assets/icon.svg packaging/linux/nabu.desktop packaging/niri/nabu.kdl; do
    install -Dm644 "$file" "$stage/$name/$file"
done
install -Dm755 packaging/linux/install.sh "$stage/$name/packaging/linux/install.sh"
install -m755 "$program" "$stage/$name/nabu"
tar --owner=0 --group=0 --sort=name -C "$stage" -czf "$out/$name.tar.gz" "$name"
echo "packed $name.tar.gz"
