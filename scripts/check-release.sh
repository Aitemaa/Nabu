#!/usr/bin/env bash
# Checks that the program, the tag and the packages name the same version: check-release.sh <nabu>
set -euo pipefail

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
if [ "${GITHUB_REF_TYPE:-}" = tag ] && [ "$GITHUB_REF_NAME" != "v$version" ]; then
    echo "::error::The tag is $GITHUB_REF_NAME and Cargo.toml says $version"
    exit 1
fi
if ! grep -qx "pkgver=$version" packaging/arch/PKGBUILD; then
    echo "::error::PKGBUILD is not at $version"
    exit 1
fi
[ "$("$1" --version | tr -d '\r')" = "nabu $version" ]
echo "Nabu $version"
