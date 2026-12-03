#!/bin/sh
# install.sh end to end in a new home: install, room service, save and file, the login files for sh and zsh,
# uninstall, and a library folder longer than a Unix socket path whose room still starts.
# usage: tests/install-sh.sh RELEASE_ARCHIVE   (its SHA256SUMS beside it)
set -eu
archive=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
here=$(cd "$(dirname "$0")/.." && pwd)
home=$(mktemp -d /tmp/bd-home.XXXXXX)
room=
cleanup() { [ -z "$room" ] || kill "$room" 2>/dev/null || true; rm -rf "$home"; }
trap cleanup EXIT
fail() { echo "FAIL $*"; exit 1; }
export HOME="$home" SHELL=/bin/zsh
# A runner may point XDG folders at its own home; the installer must write under the new one.
unset XDG_CONFIG_HOME XDG_DATA_HOME
sh "$here/install.sh" --archive "$archive" --start example >/dev/null
for f in .profile .zprofile; do grep -q '# benedict env' "$home/$f" 2>/dev/null || fail "$f does not load the benedict settings"; done
. "$home/.config/benedict/env"
benedict room serve >/dev/null 2>&1 &
room=$!
i=0
until benedict room ping >/dev/null 2>&1; do i=$((i + 1)); [ $i -lt 100 ] || fail "the room did not start"; sleep 0.1; done
out=$(benedict save --refs entities/refund.md "When may a fictional product be returned?" "Within 14 days if unused.") || fail "save: $out"
id=$(printf %s "$out" | sed -n 's/.*"record_id":\([0-9]*\).*/\1/p')
benedict file --id "$id" >/dev/null || fail "file --id $id"
kill "$room"; wait "$room" 2>/dev/null || true; room=
sh "$here/install.sh" --uninstall >/dev/null
for f in .profile .zprofile; do ! grep -q '# benedict env' "$home/$f" 2>/dev/null || fail "uninstall left the line in $f"; done
long="$home/$(printf '%090d' 0)"
sh "$here/install.sh" --archive "$archive" --library "$long" --name long >/dev/null || fail "a long library folder was refused"
. "$home/.config/benedict/long.env"
benedict room serve >/dev/null 2>&1 &
room=$!
i=0
until benedict room ping >/dev/null 2>&1; do i=$((i + 1)); [ $i -lt 100 ] || fail "the room of a long library folder did not start"; sleep 0.1; done
kill "$room"; wait "$room" 2>/dev/null || true; room=
sh "$here/install.sh" --name long --uninstall >/dev/null
[ ! -e "$home/.local/bin/benedict" ] || fail "uninstalling the last library left benedict in place"
echo "PASS install.sh: save and file after install, sh and zsh login files, uninstall, long library folder serves"
