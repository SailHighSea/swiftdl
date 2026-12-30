#!/usr/bin/env bash
# The tag for the next dev build. Takes the app version; reads the existing
# release tags on standard input, one per line. A version that already has a
# stable release is passed over, since the updater sorts v0.6.7-dev4 below v0.6.7.
set -eu
ver="$1"
tags="$(tr -d '\r')"
while grep -qxF "v$ver" <<<"$tags"; do
  ver="${ver%.*}.$((${ver##*.} + 1))"
done
n=$(awk -v p="v$ver-dev" 'index($0, p) == 1 { n++ } END { print n + 0 }' <<<"$tags")
echo "v$ver-dev$((n + 1))"
