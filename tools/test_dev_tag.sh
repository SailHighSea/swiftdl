#!/usr/bin/env bash
# Checks tools/dev_tag.sh, which numbers the release workflow's dev builds.
set -eu
cd "$(dirname "$0")"
check() { # expected, app version, existing tags...
  want="$1" ver="$2"; shift 2
  got=$(printf '%s\n' "$@" | bash dev_tag.sh "$ver")
  [ "$got" = "$want" ] || { echo "$ver with [$*]: got $got, want $want" >&2; exit 1; }
}
check v0.6.7-dev1 0.6.7
check v0.6.7-dev3 0.6.7 v0.6.7-dev2 v0.6.7-dev1 v0.6.6
check v0.6.8-dev1 0.6.7 v0.6.7 v0.6.7-dev3 v0.6.7-dev2 v0.6.7-dev1
check v0.6.8-dev2 0.6.7 v0.6.8-dev1 v0.6.7
check v0.6.9-dev1 0.6.7 v0.6.7 v0.6.8 v0.6.8-dev1
check v0.7.0-dev1 0.7.0 v0.6.7
echo "Dev tag checks passed"
