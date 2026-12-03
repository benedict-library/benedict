#!/bin/sh
# Install Benedict on Linux or macOS without Docker.
#
#   curl -fsSL https://raw.githubusercontent.com/benedict-library/benedict/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/benedict-library/benedict/main/install.sh | sh -s -- --start example
#
# It downloads the release archive and SHA256SUMS, checks the hash, puts benedict and courier in PREFIX/bin
# (default ~/.local), writes LIBRARY_CONFIG, LIBRARY_DB and LIBRARY_ROOM_SOCKET to ~/.config/benedict/env and sources
# it from ~/.profile (and ~/.zprofile for zsh, the macOS default; ~/.bash_profile when it exists; skip with
# --no-profile), and creates the library (empty, or the bundled example with --start example).
# --autostart also starts the room service at login (systemd user service or launchd agent). --uninstall removes
# what the installer added and keeps the library folder.
#
# More than one library: run it again with --name NAME. Each library gets its own folder, registry, database, room
# and autostart entry (benedict-room-NAME), and its settings go to ~/.config/benedict/NAME.env instead of the
# profile. --shared sets a library up for several people or agents: its room runs inside the operating system's
# sandbox (bwrap on Linux, sandbox-exec on macOS) and writes only its own folder; without the sandbox the installer
# stops and says why. The account's libraries are listed in ~/.config/benedict/libraries.
#
# Options (or the environment variables in brackets):
#   --version X.Y.Z [BENEDICT_VERSION]    default: the latest release
#   --prefix DIR    [BENEDICT_PREFIX]     default: ~/.local
#   --name NAME     [BENEDICT_NAME]       default: library
#   --library DIR   [BENEDICT_LIBRARY]    default: ~/.local/share/benedict/NAME
#   --start empty|example [BENEDICT_START] default: empty
#   --shared        [BENEDICT_SHARED=1]   a library several people or agents use (sandboxed room)
#   --archive FILE  [BENEDICT_ARCHIVE]    a release archive already here; SHA256SUMS must sit beside it
#   --sha256 HEX                          the expected hash instead of SHA256SUMS
set -eu

repo=benedict-library/benedict
version=${BENEDICT_VERSION:-}
prefix=${BENEDICT_PREFIX:-$HOME/.local}
name=${BENEDICT_NAME:-}
library=${BENEDICT_LIBRARY:-}
start=${BENEDICT_START:-empty}
archive=${BENEDICT_ARCHIVE:-}
sha256=
autostart=${BENEDICT_AUTOSTART:-0}
shared=${BENEDICT_SHARED:-0}
uninstall=0
profile=1
while [ $# -gt 0 ]; do
    case $1 in
        --version) version=$2; shift 2 ;;
        --prefix) prefix=$2; shift 2 ;;
        --name) name=$2; shift 2 ;;
        --library) library=$2; shift 2 ;;
        --start) start=$2; shift 2 ;;
        --archive) archive=$2; shift 2 ;;
        --sha256) sha256=$2; shift 2 ;;
        --autostart) autostart=1; shift ;;
        --shared) shared=1; shift ;;
        --no-profile) profile=0; shift ;;
        --uninstall) uninstall=1; shift ;;
        *) echo "benedict: unknown option $1" >&2; exit 2 ;;
    esac
done
say() { echo "benedict: $*"; }
die() { echo "benedict: $*" >&2; exit 1; }
# Login shells read different files: sh and bash ~/.profile (bash ~/.bash_profile first when it exists), zsh ~/.zprofile.
profiles=$HOME/.profile
[ -f "$HOME/.bash_profile" ] && profiles="$profiles $HOME/.bash_profile"
case $(uname -s):${SHELL:-} in Darwin:*|*:*zsh) profiles="$profiles $HOME/.zprofile" ;; esac
# A library folder given without a name is named after the folder, so two folders never share settings.
if [ -z "$name" ]; then
    if [ -n "$library" ]; then name=$(basename "$library" | tr -c 'A-Za-z0-9_.\n-' '-'); else name=library; fi
fi
case $name in
    ''|-*|.*|*[!A-Za-z0-9_.-]*) die "--name is letters, digits, '-', '_' or '.' (not first '-' or '.')" ;;
esac
library_given=$library
[ -n "$library" ] || library=$HOME/.local/share/benedict/$name
case $library in /*) ;; *) library=$(pwd)/$library ;; esac
case $start in empty|example) ;; *) die "--start is empty or example" ;; esac
bin=$prefix/bin
config_dir=${XDG_CONFIG_HOME:-$HOME/.config}/benedict
list=$config_dir/libraries
# The first library keeps the plain names (env, benedict-room); every other library carries its name.
if [ "$name" = library ]; then
    envfile=$config_dir/env
    unit_name=benedict-room.service
    label=library.benedict.room
else
    envfile=$config_dir/$name.env
    unit_name=benedict-room-$name.service
    label=library.benedict.room.$name
fi
unit=$HOME/.config/systemd/user/$unit_name
agent=$HOME/Library/LaunchAgents/$label.plist

if [ $uninstall = 1 ]; then
    # Given only a name, the library's folder is the one its settings name.
    if [ -z "$library_given" ] && [ -f "$envfile" ]; then
        found=$(sed -n 's|^export LIBRARY_CONFIG="\(.*\)/library.json"$|\1|p' "$envfile")
        [ -n "$found" ] && library=$found
    fi
    if [ -f "$unit" ]; then systemctl --user disable --now "$unit_name" 2>/dev/null || true; rm -f "$unit"; fi
    if [ -f "$agent" ]; then launchctl unload "$agent" 2>/dev/null || true; rm -f "$agent"; fi
    rm -f "$envfile"
    if [ -f "$list" ]; then
        { grep -vxF "$library" "$list" || true; } > "$list.benedict-tmp" && mv "$list.benedict-tmp" "$list"
    fi
    if [ "$name" = library ]; then
        for p in "$HOME/.profile" "$HOME/.bash_profile" "$HOME/.zprofile"; do
            if [ -f "$p" ] && grep -q '# benedict env' "$p"; then
                # grep -v ends with 1 when the installer's line was the only one; the file is then empty.
                { grep -v '# benedict env' "$p" || true; } > "$p.benedict-tmp" && mv "$p.benedict-tmp" "$p"
            fi
        done
    fi
    if [ -s "$list" ]; then
        say "removed the settings of the library in $library and kept the library; the programs stay for the other libraries"
    else
        rm -f "$bin/benedict" "$bin/courier" "$list"
        say "removed benedict and courier from $bin and their settings; the library in $library is kept"
    fi
    exit 0
fi

case $(uname -s)-$(uname -m) in
    Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
    Linux-aarch64|Linux-arm64) target=aarch64-unknown-linux-gnu ;;
    Darwin-arm64) target=aarch64-apple-darwin ;;
    Darwin-x86_64) target=x86_64-apple-darwin ;;
    *) die "no release for $(uname -s) $(uname -m); build from source (cargo build --release in core and courier)" ;;
esac
if command -v sha256sum >/dev/null 2>&1; then hash_of() { sha256sum "$1" | cut -d' ' -f1; }
elif command -v shasum >/dev/null 2>&1; then hash_of() { shasum -a 256 "$1" | cut -d' ' -f1; }
else die "sha256sum or shasum is needed to check the download"; fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [ -n "$archive" ]; then
    [ -f "$archive" ] || die "no archive at $archive"
    sums=$(dirname "$archive")/SHA256SUMS
else
    command -v curl >/dev/null 2>&1 || die "curl is needed to download the release"
    if [ -z "$version" ]; then
        version=$(curl -fsSL "https://api.github.com/repos/$repo/releases/latest" | sed -n 's/.*"tag_name": *"v\{0,1\}\([^"]*\)".*/\1/p' | head -n 1)
        [ -n "$version" ] || die "could not find the latest release; pass --version"
    fi
    base=https://github.com/$repo/releases/download/v$version
    archive=$work/benedict-$version-$target.tar.gz
    sums=$work/SHA256SUMS
    say "downloading Benedict $version for $target"
    curl -fsSL -o "$archive" "$base/benedict-$version-$target.tar.gz"
    curl -fsSL -o "$sums" "$base/SHA256SUMS"
fi
archive_name=$(basename "$archive")
if [ -z "$sha256" ]; then
    [ -f "$sums" ] || die "no SHA256SUMS beside $archive; pass --sha256"
    sha256=$(awk -v n="$archive_name" '$2 == n || $2 == "*" n {print $1; exit}' "$sums")
    [ -n "$sha256" ] || die "SHA256SUMS has no line for $archive_name"
fi
actual=$(hash_of "$archive")
[ "$actual" = "$sha256" ] || die "SHA-256 mismatch for $archive_name: expected $sha256, got $actual"
say "SHA-256 checked ($actual)"

tar -xzf "$archive" -C "$work"
unpacked=$(dirname "$(find "$work" -mindepth 2 -maxdepth 2 -type f -name benedict | head -n 1)")
[ -x "$unpacked/benedict" ] || die "$archive_name holds no benedict program"
mkdir -p "$bin"
for program in benedict courier; do
    cp "$unpacked/$program" "$bin/$program.new" && chmod 755 "$bin/$program.new" && mv -f "$bin/$program.new" "$bin/$program"
done

# A shared library runs only inside the sandbox: check it works here before anything else is set up.
mkdir -p "$library"
if [ "$shared" = 1 ]; then
    LIBRARY_CONFIG=$library/library.json LIBRARY_SHARED=1 "$bin/benedict" sandbox -- "$bin/benedict" --version >/dev/null ||
        die "the shared library in $library needs the sandbox named above; nothing else was set up"
fi

mkdir -p "$config_dir"
touch "$list"
grep -qxF "$library" "$list" || echo "$library" >> "$list"
{
    echo "export LIBRARY_CONFIG=\"$library/library.json\""
    echo "export LIBRARY_DB=\"$library/library.sqlite3\""
    echo "export LIBRARY_ROOM_SOCKET=\"$library/rooms.sock\""
    if [ "$shared" = 1 ]; then echo "export LIBRARY_SHARED=1"; else echo "unset LIBRARY_SHARED"; fi
    echo "case \":\$PATH:\" in *\":$bin:\"*) ;; *) export PATH=\"$bin:\$PATH\" ;; esac"
} > "$envfile"
if [ "$name" = library ] && [ $profile = 1 ]; then
    for p in $profiles; do
        grep -q '# benedict env' "$p" 2>/dev/null || echo ". \"$envfile\" # benedict env" >> "$p"
    done
fi
. "$envfile"

installed=$("$bin/benedict" --version | sed -n 's/.*"version":"\([^"]*\)".*/\1/p')
if [ -f "$LIBRARY_CONFIG" ]; then
    say "keeping the library in $library"
else
    if [ "$start" = example ]; then "$bin/benedict" init --demo >/dev/null; else "$bin/benedict" init >/dev/null; fi
    say "created the $start library in $library"
fi

if [ $autostart = 1 ]; then
    shared_env=
    [ "$shared" = 1 ] && shared_env=1
    if [ "$(uname -s)" = Darwin ]; then
        mkdir -p "$(dirname "$agent")"
        {
            echo '<?xml version="1.0" encoding="UTF-8"?>'
            echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
            echo '<plist version="1.0"><dict>'
            echo "<key>Label</key><string>$label</string>"
            echo "<key>ProgramArguments</key><array><string>$bin/benedict</string><string>room</string><string>serve</string></array>"
            echo '<key>EnvironmentVariables</key><dict>'
            echo "<key>LIBRARY_CONFIG</key><string>$library/library.json</string>"
            echo "<key>LIBRARY_DB</key><string>$library/library.sqlite3</string>"
            echo "<key>LIBRARY_ROOM_SOCKET</key><string>$library/rooms.sock</string>"
            [ -n "$shared_env" ] && echo "<key>LIBRARY_SHARED</key><string>1</string>"
            echo '</dict>'
            echo '<key>RunAtLoad</key><true/><key>KeepAlive</key><true/>'
            echo '</dict></plist>'
        } > "$agent"
        launchctl unload "$agent" 2>/dev/null || true
        launchctl load "$agent"
    else
        mkdir -p "$(dirname "$unit")"
        {
            echo '[Unit]'
            echo "Description=Benedict room service ($name)"
            echo
            echo '[Service]'
            echo "Environment=LIBRARY_CONFIG=$library/library.json"
            echo "Environment=LIBRARY_DB=$library/library.sqlite3"
            echo "Environment=LIBRARY_ROOM_SOCKET=$library/rooms.sock"
            [ -n "$shared_env" ] && echo "Environment=LIBRARY_SHARED=1"
            echo "ExecStart=$bin/benedict room serve"
            echo 'Restart=on-failure'
            echo
            echo '[Install]'
            echo 'WantedBy=default.target'
        } > "$unit"
        systemctl --user daemon-reload
        systemctl --user enable --now "$unit_name"
    fi
    say "the room service ($name) starts at login"
fi
say "Benedict $installed is ready in $bin"
if [ "$name" = library ]; then
    say "open a new shell or run: . $envfile"
else
    say "use this library in a shell with: . $envfile"
fi
if [ "$shared" = 1 ]; then
    say "a shared library: its room runs in the sandbox; give each caller a pass with: benedict gate pass add NAME"
fi
say "start the room: benedict room serve   then: benedict search WORDS / benedict read PAGE.md"
