#!/usr/bin/env bash
# Bump the 4-level version (MAJOR.FEATURE.CHANGE.FIX) everywhere it lives.
# usage: scripts/bump.sh 0.5.8.1
set -euo pipefail
cd "$(dirname "$0")/.."
new="${1:?usage: scripts/bump.sh MAJOR.FEATURE.CHANGE.FIX}"
[[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "need 4 numbers, e.g. 0.5.8.1" >&2; exit 1; }
old="$(cat VERSION)"
semver="${new%.*}"   # cargo only accepts 3 levels
echo "$new" > VERSION
sed -i "0,/^version = \".*\"/s//version = \"$semver\"/" Cargo.toml
sed -i -e "s/version-$old-/version-$new-/" -e "s/·\( *\)v$old\$/·\1v$new/" README.md
cargo update -p lairz --offline >/dev/null 2>&1 || cargo generate-lockfile --offline >/dev/null 2>&1 || true
echo "v$old -> v$new"
