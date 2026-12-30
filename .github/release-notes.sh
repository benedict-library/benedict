#!/usr/bin/env bash
# The changelog (standard input) from the section of VERSION down to the one of LAST, the version published before it.
# usage: release-notes.sh VERSION LAST
set -euo pipefail
awk -v v="## [$1]" -v last="## [$2]" '
  /^## \[/ { if (index($0, last) == 1) exit; if (index($0, v) == 1) { on = 1; first = 1 } }
  on && !first { print }
  { first = 0 }
'
