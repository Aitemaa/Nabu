#!/usr/bin/env bash
# Installs the packed program and changes a file with it: test-tarball.sh <folder with the tarball>
# Only for a throwaway system, because it installs Nabu in the home folder.
set -euo pipefail

work="$(mktemp -d)"
tar -xzf "$1"/nabu-*-linux-x64.tar.gz -C "$work" --strip-components=1
"$work/packaging/linux/install.sh" > /dev/null
nabu="$HOME/.local/bin/nabu"
"$nabu" --version
grep -qx "Exec=\"$nabu\" open %f" "$HOME/.local/share/applications/nabu.desktop"
[ -s "$HOME/.local/share/icons/hicolor/scalable/apps/nabu.svg" ]
mkdir "$work/in"
echo one > "$work/a.txt"
"$nabu" move "$work/a.txt" "$work/in/" > /dev/null
[ -e "$work/in/a.txt" ]
"$nabu" undo > /dev/null
[ -e "$work/a.txt" ]
echo "Installed, moved a file and put it back."
