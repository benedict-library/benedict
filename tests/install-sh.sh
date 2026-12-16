#!/bin/sh
# install.sh end to end in a new home: install, room service, save and file, the login files for sh and zsh,
# uninstall, a library folder longer than a Unix socket path whose room still starts, and the plugin for the agents'
# programs found on the computer (stand-ins here, which keep what they were asked).
# usage: tests/install-sh.sh RELEASE_ARCHIVE   (its SHA256SUMS beside it)
set -eu
archive=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
here=$(cd "$(dirname "$0")/.." && pwd)
home=$(mktemp -d /tmp/bd-home.XXXXXX)
room=
cleanup() { [ -z "$room" ] || kill "$room" 2>/dev/null || true; rm -rf "$home"; }
trap cleanup EXIT
fail() { echo "FAIL $*"; exit 1; }
# The release the installer belongs to, the version of the programs (core/tests/version.rs checks they agree).
release=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$here/core/Cargo.toml" | head -n 1)
export HOME="$home" SHELL=/bin/zsh
# A runner may point XDG folders at its own home; the installer must write under the new one.
unset XDG_CONFIG_HOME XDG_DATA_HOME
# Like the real ones, the stand-ins read standard input, which is the installer itself under "curl | sh". Codex lists
# one marketplace with -m; without it, it reaches the remote marketplaces too and can wait for minutes.
mkdir -p "$home/programs"
for p in claude codex; do
    cat > "$home/programs/$p" <<'STANDIN'
#!/bin/sh
cat >/dev/null
me=$(basename "$0")
echo "$*" >> "$HOME/$me.asked"
case "$*" in
    "plugin list"|"plugin list -m benedict") if [ -e "$HOME/$me.has" ]; then echo "benedict@benedict  installed, enabled"; else echo "benedict@benedict  not installed"; fi ;;
    "plugin install benedict@benedict"|"plugin add benedict@benedict") touch "$HOME/$me.has" ;;
    "plugin uninstall benedict@benedict"|"plugin remove benedict@benedict") rm -f "$HOME/$me.has" ;;
esac
STANDIN
    chmod 755 "$home/programs/$p"
done
PATH="$home/programs:$PATH"; export PATH
# The embedding server is 330 MB: here a stand-in is already in its place, as after an earlier install.
embedder=$home/.local/share/benedict-embedder
stand_in() { mkdir -p "$embedder"; printf '%s\n' "$home/programs/server" "$home/server.started" > "$embedder/server.args"; }
printf '#!/bin/sh\necho "$$" > "$1"\nexec sleep 600\n' > "$home/programs/server"; chmod 755 "$home/programs/server"
export BENEDICT_SEMANTIC=off
# The service managers are stand-ins as well: they keep what they were asked, and the user's systemd is missing when
# the file no-systemd says so.
for p in systemctl launchctl; do
    cat > "$home/programs/$p" <<'STANDIN'
#!/bin/sh
me=$(basename "$0")
echo "$*" >> "$HOME/$me.asked"
case "$*" in "--user show-environment") [ ! -e "$HOME/no-systemd" ] ;; esac
STANDIN
    chmod 755 "$home/programs/$p"
done
# Run from a plain folder the installer makes an empty library, so the runs here do not take the repository in.
cd "$home"
# A courier of your own (another tool's, a wrapper) is set aside, not overwritten, and comes back on uninstall.
mkdir -p "$home/.local/bin"
printf '#!/bin/sh\necho my-own-courier\n' > "$home/.local/bin/courier"; chmod 755 "$home/.local/bin/courier"
said=$(sh "$here/install.sh" --archive "$archive" --start example --no-hooks) || fail "install: $said"
# The room starts now and at every login without a question; nothing is left for the person to start.
case $(uname -s) in
    Darwin) [ -f "$home/Library/LaunchAgents/library.benedict.room.plist" ] && grep -q '^load ' "$home/launchctl.asked" ;;
    *) [ -f "$home/.config/systemd/user/benedict-room.service" ] && grep -qx -- '--user restart benedict-room.service' "$home/systemctl.asked" ;;
esac || fail "the room does not start by default: $said"
case $said in *"room serve"*) fail "a started room is still left to the person: $said" ;; esac
# --no-autostart leaves the room to the person and says how to start it.
said=$(sh "$here/install.sh" --archive "$archive" --name off --start empty --no-hooks --no-autostart) || fail "install --no-autostart: $said"
[ ! -e "$home/.config/systemd/user/benedict-room-off.service" ] && [ ! -e "$home/Library/LaunchAgents/library.benedict.room.off.plist" ] || fail "--no-autostart still set up the room service"
case $said in *"benedict room serve"*) ;; *) fail "--no-autostart does not say how to start the room: $said" ;; esac
sh "$here/install.sh" --name off --uninstall >/dev/null
# Where the account has no systemd of its own (a container, WSL without it) the install still ends and says so.
if [ "$(uname -s)" = Linux ]; then
    touch "$home/no-systemd"
    said=$(sh "$here/install.sh" --archive "$archive" --name nosd --start empty --no-hooks) || fail "install without systemd: $said"
    [ ! -e "$home/.config/systemd/user/benedict-room-nosd.service" ] || fail "a unit was written without systemd"
    case $said in *"benedict room serve"*) ;; *) fail "without systemd nothing says how to start the room: $said" ;; esac
    sh "$here/install.sh" --name nosd --uninstall >/dev/null
    rm -f "$home/no-systemd"
fi
# Without --version the installer fetches its own release, never the latest one; a missing one is named.
mkdir -p "$home/offline"
printf '#!/bin/sh\necho "$*" >> "$HOME/curl.asked"\nexit 22\n' > "$home/offline/curl"; chmod 755 "$home/offline/curl"
said=$(PATH="$home/offline:$PATH" sh "$here/install.sh" --name pin --start empty --no-hooks 2>&1) && fail "an install without its download went on: $said"
grep -q "releases/download/v$release/" "$home/curl.asked" || fail "the installer did not fetch Benedict $release: $(cat "$home/curl.asked")"
! grep -q 'releases/latest' "$home/curl.asked" || fail "the installer asked for the latest release"
case $said in *"Benedict $release"*) ;; *) fail "nothing says which release is missing: $said" ;; esac
# A program older than its installer stops the install before it replaces anything, and names the installer it needs.
old=$home/old; mkdir -p "$old/benedict-old"
cat > "$old/benedict-old/benedict" <<'OLD'
#!/bin/sh
echo '{"version":"0.4.0"}'
OLD
chmod 755 "$old/benedict-old/benedict"; cp "$old/benedict-old/benedict" "$old/benedict-old/courier"
(cd "$old" && tar -czf benedict-old.tar.gz benedict-old && { sha256sum benedict-old.tar.gz 2>/dev/null || shasum -a 256 benedict-old.tar.gz; } > SHA256SUMS)
said=$(sh "$here/install.sh" --archive "$old/benedict-old.tar.gz" --name old --start empty --no-hooks 2>&1) && fail "an older program was installed: $said"
case $said in *"v0.4.0/install.sh"*) ;; *) fail "nothing says which installer the older program needs: $said" ;; esac
! cmp -s "$old/benedict-old/benedict" "$home/.local/bin/benedict" || fail "the older program replaced benedict"
[ ! -e "$home/claude.asked" ] || fail "--no-hooks still asked Claude Code: $(cat "$home/claude.asked")"
grep -q my-own-courier "$home/.local/bin/courier.before-benedict" 2>/dev/null || fail "the installer overwrote a courier it did not put there"
# The courier gets its deny list from the settings file even in a shell that read no login file.
[ -f "$home/.config/benedict/courier.env" ] || fail "no courier settings file"
if env -u COURIER_DENY "$home/.local/bin/courier" --why test -- 'rm -rf /nonexistent-benedict-test' >/dev/null 2>&1; then
    fail "the courier ran rm -rf without the deny list of courier.env"
fi
echo 'COURIER_SHOW=1000 # mine' >> "$home/.config/benedict/courier.env"
said=$(sh -s -- --archive "$archive" < "$here/install.sh") || fail "install from standard input: $said"
case $said in *"is ready in"*) ;; *) fail "a program read the rest of the installer: $said" ;; esac
grep -qx 'plugin marketplace add benedict-library/benedict' "$home/claude.asked" || fail "Claude Code did not get the marketplace"
[ -e "$home/claude.has" ] && [ -e "$home/codex.has" ] || fail "the plugin was not installed: $said"
case $said in *"/hooks"*) ;; *) fail "nothing says that Codex runs the hook after a review: $said" ;; esac
! grep -qx 'plugin list' "$home/codex.asked" || fail "Codex was asked for the plugins of every marketplace, which can wait for minutes"
: > "$home/claude.asked"
sh "$here/install.sh" --archive "$archive" >/dev/null
! grep -q 'add\|install' "$home/claude.asked" || fail "a second install changed a plugin that is there"
grep -q 'COURIER_SHOW=1000 # mine' "$home/.config/benedict/courier.env" || fail "a second install replaced the courier settings"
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
grep -q my-own-courier "$home/.local/bin/courier" 2>/dev/null || fail "uninstall did not put back the courier that was there"
[ ! -e "$home/.local/bin/courier.before-benedict" ] || fail "uninstall left courier.before-benedict"
[ ! -e "$home/claude.has" ] && [ ! -e "$home/codex.has" ] || fail "uninstall left the plugin"
# The hook of a plugin that stayed says nothing when the program is gone.
out=$(echo '{}' | PATH=/usr/bin:/bin HOME="$home" sh "$here/hooks/library.sh" 2>&1) && [ -z "$out" ] || fail "the hook without benedict: $out"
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
grep -q my-own-courier "$home/.local/bin/courier" 2>/dev/null || fail "a reinstall and uninstall lost the courier that was there"
rm -f "$home/.local/bin/courier"
# Run inside a git project, the installer asks before that project becomes the library, and the first search finds its
# decision. Whoever says no, or cannot be asked, gets an empty library.
rm -rf "$home/.local/share/benedict"
work=$home/river-app
mkdir -p "$work/docs" "$work/src"
# macOS: /tmp is /private/tmp, and the installer names the project as the system resolves it.
work=$(cd "$work" && pwd -P)
printf '# Storage\nWe chose SQLite over Redis because one file is enough.\n' > "$work/docs/storage.md"
git -C "$work" init -q
before=$(git -C "$work" status --porcelain)
began=$(date +%s)
echo n > "$home/no"; echo > "$home/yes"
for answer in "$home/no" "$home/nobody"; do
    said=$(cd "$work/src" && BENEDICT_TERMINAL=$answer sh "$here/install.sh" --archive "$archive" 2>&1) || fail "install with the answer $answer: $said"
    ! grep -q shelf_root "$home/.local/share/benedict/library/library.json" || fail "the project came in with the answer $answer: $said"
    sh "$here/install.sh" --uninstall >/dev/null
    rm -rf "$home/.local/share/benedict"
done
case $said in *"--folder $work"*) ;; *) fail "nothing says how the project comes in later: $said" ;; esac
stand_in
said=$(cd "$work/src" && BENEDICT_SEMANTIC=on BENEDICT_TERMINAL=$home/yes sh "$here/install.sh" --archive "$archive") || fail "install inside a project: $said"
case $said in *"the model your agent uses"*) ;; *) fail "nothing says where lines of the project go: $said" ;; esac
case $said in *"1 document(s) of $work"*) ;; *) fail "nothing says which project came in: $said" ;; esac
. "$home/.config/benedict/env"
benedict room serve >/dev/null 2>&1 &
room=$!
i=0
until benedict room ping >/dev/null 2>&1; do i=$((i + 1)); [ $i -lt 100 ] || fail "the project's room did not start"; sleep 0.1; done
[ -s "$home/server.started" ] || fail "the room did not start the embedding server"
unset LIBRARY_EMBED_URL
found=$(benedict search "why SQLite over Redis")
case $found in *shelf:docs/storage.md*) ;; *) fail "the first search missed the project's decision: $found" ;; esac
[ $(($(date +%s) - began)) -lt 600 ] || fail "ten minutes passed before the first answer"
kill "$room"; wait "$room" 2>/dev/null || true; room=
i=0
while kill -0 "$(cat "$home/server.started")" 2>/dev/null; do i=$((i + 1)); [ $i -lt 50 ] || fail "the embedding server outlived the room"; sleep 0.1; done
[ "$(git -C "$work" status --porcelain)" = "$before" ] || fail "the installer changed the project"
sh "$here/install.sh" --uninstall >/dev/null
[ ! -e "$embedder" ] || fail "uninstalling the last library left the embedding server"
rm -rf "$home/.local/share/benedict"
# Without it the search goes by words, and the room still follows the project.
BENEDICT_SEMANTIC=on sh "$here/install.sh" --archive "$archive" --semantic off --start empty >/dev/null
! grep -q 'export LIBRARY_EMBED' "$home/.config/benedict/env" || fail "--semantic off set an embedding server"
grep -q 'export LIBRARY_CARE=1' "$home/.config/benedict/env" || fail "the room is not told to keep the library"
sh "$here/install.sh" --uninstall >/dev/null
rm -rf "$home/.local/share/benedict"
# An embedding server of your own (a GPU, your model): nothing is downloaded and the room uses it.
BENEDICT_SEMANTIC= sh "$here/install.sh" --archive "$archive" --start empty --embed-url http://127.0.0.1:9 --embed-model mine >/dev/null
grep -q 'export LIBRARY_EMBED_URL=http://127.0.0.1:9' "$home/.config/benedict/env" || fail "--embed-url is not the room's embedding server"
grep -q 'export LIBRARY_EMBED_MODEL=mine' "$home/.config/benedict/env" || fail "--embed-model is not its model"
! grep -q 'LIBRARY_EMBED_SERVER=' "$home/.config/benedict/env" || fail "a server of your own still started the downloaded one"
[ ! -e "$embedder" ] || fail "a server of your own still downloaded one"
sh "$here/install.sh" --uninstall >/dev/null
rm -rf "$home/.local/share/benedict"
# A home folder kept in git is not a project: everything in it would come in.
git -C "$home" init -q
sh "$here/install.sh" --archive "$archive" >/dev/null
! grep -q shelf_root "$home/.local/share/benedict/library/library.json" || fail "the whole home folder became the library"
sh "$here/install.sh" --uninstall >/dev/null
# A named folder wins, also one without git.
mkdir -p "$home/notes"; echo '# One' > "$home/notes/a.md"
sh "$here/install.sh" --archive "$archive" --name notes --folder notes >/dev/null || fail "--folder was refused"
grep -q "$home/notes" "$home/.local/share/benedict/notes/library.json" || fail "--folder is not the library's shelf"
sh "$here/install.sh" --name notes --uninstall >/dev/null
echo "PASS install.sh: plugin for Claude Code and Codex, save and file after install, sh and zsh login files, uninstall, long library folder serves, the project you are in becomes the library"
