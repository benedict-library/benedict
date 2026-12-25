#!/bin/sh
# Install Benedict on Linux or macOS without Docker.
#
#   curl -fsSL https://raw.githubusercontent.com/benedict-library/benedict/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/benedict-library/benedict/main/install.sh | sh -s -- --start example
#
# Run it inside a git project and it asks whether that project's documents become the library, found from the first
# search on; --folder names a folder without a question. The folder is only read.
#
# It downloads the release archive and SHA256SUMS, checks the hash, puts benedict and courier in PREFIX/bin
# (default ~/.local), writes LIBRARY_CONFIG, LIBRARY_DB and LIBRARY_ROOM_SOCKET to ~/.config/benedict/env and sources
# it from ~/.profile (and ~/.zprofile for zsh, the macOS default; ~/.bash_profile when it exists; skip with
# --no-profile), and creates the library (of the project you are in, of --folder, empty, or the bundled example with --start example).
# The room service starts now and at every login (systemd user service or launchd agent), and so does the librarian,
# which keeps the library on a daily schedule as in a Docker installation (--librarian off leaves it out); --no-autostart
# leaves both to you, and an account without its own systemd is told how to start the room. --uninstall removes
# what the installer added and keeps the library folder. A benedict or courier already in PREFIX/bin that an earlier
# install did not put there is kept as NAME.before-benedict and put back when the last library is removed.
#
# When Claude Code or Codex is on the computer, the installer adds the Benedict plugin with that program's own plugin
# command, so each request arrives with the library's earlier answers (docs/hooks.md). --no-hooks leaves them alone.
#
# The room keeps the library itself: it follows what is written in the project, and starts the embedding server for
# search by meaning (llama.cpp and EmbeddingGemma 2, 330 MB, downloaded once, checked against the hashes below). It
# listens on this computer only. --semantic off leaves it out; the search then goes by words.
#
# More than one library: run it again with --name NAME. Each library gets its own folder, registry, database, room
# and autostart entry (benedict-room-NAME), and its settings go to ~/.config/benedict/NAME.env instead of the
# profile. --shared sets a library up for several people or agents: its room runs inside the operating system's
# sandbox (bwrap on Linux, sandbox-exec on macOS) and writes only its own folder; without the sandbox the installer
# stops and says why. The account's libraries are listed in ~/.config/benedict/libraries.
#
# Options (or the environment variables in brackets):
#   --version X.Y.Z [BENEDICT_VERSION]    default: the release this installer belongs to (release= below)
#   --prefix DIR    [BENEDICT_PREFIX]     default: ~/.local
#   --name NAME     [BENEDICT_NAME]       default: library
#   --library DIR   [BENEDICT_LIBRARY]    default: ~/.local/share/benedict/NAME
#   --folder DIR    [BENEDICT_FOLDER]     the library's documents; default: the git project you are in, after you say yes
#   --start empty|example [BENEDICT_START] an empty or example library instead
#   --semantic on|off [BENEDICT_SEMANTIC] search by meaning too; default: on when the memory allows it and it is not shared
#   --embed-url URL [BENEDICT_EMBED_URL]  an embedding server of your own (a GPU, your model) instead of downloading one
#   --embed-model NAME [BENEDICT_EMBED_MODEL] its model's name; default: embeddinggemma-2
#   --no-hooks      [BENEDICT_HOOKS=0]    do not add the plugin to Claude Code and Codex
#   --no-autostart  [BENEDICT_AUTOSTART=0] do not start the room service now and at login
#   --librarian on|off [BENEDICT_LIBRARIAN] the librarian's daily cycle beside the room; default: on
#   --memory SIZE   [BENEDICT_MEMORY]     each service's memory limit (systemd MemoryMax), as in Docker; default: 1G
#   --shared        [BENEDICT_SHARED=1]   a library several people or agents use (sandboxed room)
#   --archive FILE  [BENEDICT_ARCHIVE]    a release archive already here; SHA256SUMS must sit beside it
#   --sha256 HEX                          the expected hash instead of SHA256SUMS
set -eu

repo=benedict-library/benedict
# The release whose options this installer uses; it moves with the programs' version (core/tests/version.rs checks).
release=0.6.0
version=${BENEDICT_VERSION:-}
prefix=${BENEDICT_PREFIX:-$HOME/.local}
name=${BENEDICT_NAME:-}
library=${BENEDICT_LIBRARY:-}
start=${BENEDICT_START:-}
folder=${BENEDICT_FOLDER:-}
archive=${BENEDICT_ARCHIVE:-}
sha256=
autostart=${BENEDICT_AUTOSTART:-1}
librarian=${BENEDICT_LIBRARIAN:-on}
memory_limit=${BENEDICT_MEMORY:-1G}
shared=${BENEDICT_SHARED:-0}
hooks=${BENEDICT_HOOKS:-1}
semantic=${BENEDICT_SEMANTIC:-}
embed_url=${BENEDICT_EMBED_URL:-}
embed_model=${BENEDICT_EMBED_MODEL:-}
uninstall=0
profile=1
while [ $# -gt 0 ]; do
    case $1 in
        --version) version=$2; shift 2 ;;
        --prefix) prefix=$2; shift 2 ;;
        --name) name=$2; shift 2 ;;
        --library) library=$2; shift 2 ;;
        --start) start=$2; shift 2 ;;
        --folder) folder=$2; shift 2 ;;
        --archive) archive=$2; shift 2 ;;
        --sha256) sha256=$2; shift 2 ;;
        --autostart) autostart=1; shift ;;
        --no-autostart) autostart=0; shift ;;
        --librarian) librarian=$2; shift 2 ;;
        --memory) memory_limit=$2; shift 2 ;;
        --shared) shared=1; shift ;;
        --no-profile) profile=0; shift ;;
        --no-hooks) hooks=0; shift ;;
        --semantic) semantic=$2; shift 2 ;;
        --embed-url) embed_url=$2; shift 2 ;;
        --embed-model) embed_model=$2; shift 2 ;;
        --uninstall) uninstall=1; shift ;;
        *) echo "benedict: unknown option $1" >&2; exit 2 ;;
    esac
done
say() { echo "benedict: $*"; }
die() { echo "benedict: $*" >&2; exit 1; }
case $librarian in on|off) ;; *) die "--librarian takes on or off" ;; esac
# A size as Docker writes it (1g, 512m) or as systemd does (1G, 512M).
case $memory_limit in ''|*[!0-9KMGTkmgt]*|[!0-9]*) die "--memory is a size such as 1G or 512M" ;; esac
memory_limit=$(printf %s "$memory_limit" | tr kmgt KMGT)
# Standard input is this script under "curl | sh", so the answer comes from the terminal. No terminal: no answer.
terminal=${BENEDICT_TERMINAL:-/dev/tty}
agreed() {
    ( : < "$terminal" ) 2>/dev/null || return 2
    printf 'benedict: %s [Y/n] ' "$*" >&2
    read -r answer < "$terminal" || return 2
    case $answer in ''|[Yy]*) return 0 ;; *) return 1 ;; esac
}
# The agents' programs read standard input, which is this script under "curl | sh", so they get an empty one.
# Codex lists one marketplace with -m; without it, it also reaches the remote marketplaces and can wait for minutes.
has_plugin() {
    case $1 in codex) only="-m benedict" ;; *) only= ;; esac
    "$1" plugin list $only </dev/null 2>/dev/null | grep 'benedict@benedict' | grep -qv 'not installed'
}
# add_plugin PROGRAM ITS_INSTALL_WORD NAME: a plugin that is already there, also a disabled one, stays as it is.
add_plugin() {
    command -v "$1" >/dev/null 2>&1 || return 1
    has_plugin "$1" && return 1
    "$1" plugin marketplace add "$repo" </dev/null >/dev/null 2>&1 || true
    if "$1" plugin "$2" benedict@benedict </dev/null >/dev/null 2>&1; then
        say "$3 has the Benedict plugin: requests arrive with the library's earlier answers (turn it off: $1 plugin $4 benedict@benedict)"
    else
        say "$3 did not take the Benedict plugin; add it later: $1 plugin marketplace add $repo, then $1 plugin $2 benedict@benedict"
        return 1
    fi
}
remove_plugin() {
    command -v "$1" >/dev/null 2>&1 && has_plugin "$1" || return 0
    "$1" plugin "$2" benedict@benedict </dev/null >/dev/null 2>&1 || say "remove the plugin with: $1 plugin $2 benedict@benedict"
    "$1" plugin marketplace remove benedict </dev/null >/dev/null 2>&1 || true
}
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
case $semantic in ''|on|off) ;; *) die "--semantic is on or off" ;; esac
case $start in ''|empty|example) ;; *) die "--start is empty or example" ;; esac
[ -z "$start" ] || [ -z "$folder" ] || die "use --start or --folder, not both"
# The project you are in, unless it is the whole home folder kept in git. It comes in when you say so.
if [ -z "$start$folder" ] && [ $uninstall = 0 ]; then
    folder=$(git rev-parse --show-toplevel 2>/dev/null || true)
    if [ -n "$folder" ] && [ "$(cd "$folder" && pwd -P)" = "$(cd "$HOME" && pwd -P)" ]; then folder=; fi
    if [ -n "$folder" ] && [ ! -f "$library/library.json" ]; then
        say "this folder is the project $folder. Its .md and .txt documents can be your library. They are only read and stay on"
        say "this computer; lines that fit a request go with it to the model your agent uses (Anthropic, OpenAI, ...)."
        if agreed "use its documents?"; then :; else
            [ $? = 1 ] || say "nobody was there to answer, so they stay out; to use them run this again with --folder $folder"
            folder=
        fi
    fi
fi
bin=$prefix/bin
config_dir=${XDG_CONFIG_HOME:-$HOME/.config}/benedict
list=$config_dir/libraries
# The first library keeps the plain names (env, benedict-room); every other library carries its name.
if [ "$name" = library ]; then
    envfile=$config_dir/env
    unit_name=benedict-room.service
    label=library.benedict.room
    keeper_name=benedict-librarian.service
    keeper_label=library.benedict.librarian
else
    envfile=$config_dir/$name.env
    unit_name=benedict-room-$name.service
    label=library.benedict.room.$name
    keeper_name=benedict-librarian-$name.service
    keeper_label=library.benedict.librarian.$name
fi
# The embedding server and its model, one for all libraries of the account.
embedder=${XDG_DATA_HOME:-$HOME/.local/share}/benedict-embedder
unit=$HOME/.config/systemd/user/$unit_name
agent=$HOME/Library/LaunchAgents/$label.plist
keeper_unit=$HOME/.config/systemd/user/$keeper_name
keeper_agent=$HOME/Library/LaunchAgents/$keeper_label.plist
# The librarian's cycle as install-project runs it: once a day, for a year, then systemd or launchd starts it again.
keeper_args="librarian --iterations 365 --interval 86400"

if [ $uninstall = 1 ]; then
    # Given only a name, the library's folder is the one its settings name.
    if [ -z "$library_given" ] && [ -f "$envfile" ]; then
        found=$(sed -n 's|^export LIBRARY_CONFIG="\(.*\)/library.json"$|\1|p' "$envfile")
        [ -n "$found" ] && library=$found
    fi
    if [ -f "$unit" ]; then systemctl --user disable --now "$unit_name" 2>/dev/null || true; rm -f "$unit"; fi
    if [ -f "$agent" ]; then launchctl unload "$agent" 2>/dev/null || true; rm -f "$agent"; fi
    if [ -f "$keeper_unit" ]; then systemctl --user disable --now "$keeper_name" 2>/dev/null || true; rm -f "$keeper_unit"; fi
    if [ -f "$keeper_agent" ]; then launchctl unload "$keeper_agent" 2>/dev/null || true; rm -f "$keeper_agent"; fi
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
        remove_plugin claude uninstall
        remove_plugin codex remove
        rm -f "$bin/benedict" "$bin/courier" "$list"
        rm -rf "$embedder"
        say "removed benedict and courier from $bin and their settings; the library in $library is kept"
        for program in benedict courier; do
            if [ -e "$bin/$program.before-benedict" ]; then
                mv "$bin/$program.before-benedict" "$bin/$program"
                say "put back the $program that was in $bin before Benedict"
            fi
        done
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
    [ -n "$version" ] || version=$release
    base=https://github.com/$repo/releases/download/v$version
    archive=$work/benedict-$version-$target.tar.gz
    sums=$work/SHA256SUMS
    say "downloading Benedict $version for $target"
    curl -fsSL -o "$archive" "$base/benedict-$version-$target.tar.gz" && curl -fsSL -o "$sums" "$base/SHA256SUMS" ||
        die "Benedict $version for $target could not be downloaded from $base"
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
# An older program lacks options this installer passes it (init --folder, ...): stop before anything is replaced.
got=$("$unpacked/benedict" --version | sed -n 's/.*"version":"\([^"]*\)".*/\1/p')
if awk -v a="$got" -v b="$release" 'BEGIN { split(a, x, "."); split(b, y, "."); for (i = 1; i <= 3; i++) { if (x[i] + 0 < y[i] + 0) exit 0; if (x[i] + 0 > y[i] + 0) exit 1 } exit 1 }'; then
    die "this installer is for Benedict $release and $archive_name holds $got; install $got with its own installer: https://raw.githubusercontent.com/$repo/v$got/install.sh"
fi
mkdir -p "$bin"
replaced=0
cmp -s "$unpacked/benedict" "$bin/benedict" 2>/dev/null || replaced=1
for program in benedict courier; do
    # A program of the same name that an earlier install did not put there (another tool's courier, a wrapper of your
    # own) is kept beside it as NAME.before-benedict; removing the last library puts it back.
    if [ -e "$bin/$program" ] && [ ! -s "$list" ] && [ ! -e "$bin/$program.before-benedict" ] &&
        ! cmp -s "$unpacked/$program" "$bin/$program"; then
        mv "$bin/$program" "$bin/$program.before-benedict"
        say "kept the $program that was in $bin as $program.before-benedict; --uninstall puts it back"
    fi
    # The same program stays the very file the running rooms started from, so their gates can start it.
    cmp -s "$unpacked/$program" "$bin/$program" 2>/dev/null && continue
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
# The courier reads what the environment leaves unset from courier.env, so an agent's shell that skips the login files
# still gets it (docs/courier.md). The first install writes it with a deny list for common accidents; after that the
# files are the user's and stay as they are.
if [ ! -f "$config_dir/courier.env" ]; then
    [ -f "$config_dir/courier.deny" ] || cat > "$config_dir/courier.deny" <<'DENY'
# One rule per line, name: regex (case-insensitive). It catches accidents; it is not a security boundary (docs/courier.md).
rm -rf: \brm\s+-\S*r\S*f
force push: \bgit\s+push\b.*\s(--force|-f)\b
disk format: (^|[;&|]\s*)(sudo\s+)?mkfs
raw disk write: \bdd\b.*\bof=/dev/
power off: (^|[;&|]\s*)(sudo\s+)?(shutdown|reboot|poweroff|halt)\b
DENY
    printf '# courier settings; the environment wins (docs/courier.md)\nCOURIER_DENY=%s\n' "$config_dir/courier.deny" > "$config_dir/courier.env"
fi
{
    echo "export LIBRARY_CONFIG=\"$library/library.json\""
    echo "export LIBRARY_DB=\"$library/library.sqlite3\""
    echo "export LIBRARY_ROOM_SOCKET=\"$library/rooms.sock\""
    if [ "$shared" = 1 ]; then echo "export LIBRARY_SHARED=1"; else echo "unset LIBRARY_SHARED"; fi
    echo "export LIBRARY_CARE=1"
    echo "unset LIBRARY_EMBED_URL LIBRARY_EMBED_MODEL LIBRARY_EMBED_SERVER"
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
    [ -z "$folder" ] || grep -qF "\"$folder\"" "$LIBRARY_CONFIG" || say "$folder is not added to it; for a library of its own run this again with --name NAME --folder $folder"
elif [ -n "$folder" ]; then
    made=$("$bin/benedict" init --folder "$folder") || exit 1
    say "the library in $library reads $(printf %s "$made" | sed -n 's/.*"documents":\([0-9]*\).*/\1/p') document(s) of $folder"
    say "ask for a past decision of that project: benedict search WORDS; the room follows its changes"
else
    if [ "$start" = example ]; then "$bin/benedict" init --demo >/dev/null; else "$bin/benedict" init >/dev/null; fi
    say "created the ${start:-empty} library in $library"
fi

# fetch URL FILE SHA256: a download that stops goes on where it stopped when the installer runs again.
fetch() {
    [ -f "$2" ] && [ "$(hash_of "$2")" = "$3" ] && return 0
    # In a terminal a bar shows the download, which can take minutes; elsewhere it stays quiet.
    if [ -t 2 ]; then progress=--progress-bar; else progress=-sS; fi
    curl -fL $progress -C - -o "$2.part" "$1" || return 1
    if [ "$(hash_of "$2.part")" != "$3" ]; then rm -f "$2.part"; return 1; fi
    mv -f "$2.part" "$2"
}
# The server build of the Docker installation (compose.yaml) and the same model in 8 bits: half the download and a quarter
# less memory, and the same order of results (docs/embedding.md).
get_embedder() {
    [ ! -f "$embedder/server.args" ] || return 0
    build=b12464
    case $target in
        x86_64-unknown-linux-gnu) part=ubuntu-x64 sum=7dd1899af7f0ddda42920d383b7dcda7097c1e5e45fcef582b68ea66badb46de ;;
        aarch64-unknown-linux-gnu) part=ubuntu-arm64 sum=cdc29168b4a214c5e4c796c8218694b7ece9317ddf1e1641b4325b0f0dd6eaa3 ;;
        aarch64-apple-darwin) part=macos-arm64 sum=95cb3cf68c5534bebe598c4f95576fcca28444627de2373293512759e3ffa925 ;;
        *) part=macos-x64 sum=7fea952a34e74a63f7ed6fbc5469be3f50374a8906e849d30459fc57ba01ca56 ;;
    esac
    mkdir -p "$embedder"
    say "downloading the embedding server and its model for search by meaning (330 MB, once)"
    fetch "https://github.com/ggml-org/llama.cpp/releases/download/$build/llama-$build-bin-$part.tar.gz" "$embedder/server.tar.gz" $sum || return 1
    fetch https://huggingface.co/ggml-org/embeddinggemma-2-GGUF/resolve/6ea3e3a309d12a4779cfda98b8c19800d2d5da71/embeddinggemma-2-Q8_0.gguf \
        "$embedder/embeddinggemma-2-Q8_0.gguf" 2188ac1deca4b77dffefd603c2776a9d76d9d74ec01841392982ebb840b09135 || return 1
    tar -xzf "$embedder/server.tar.gz" -C "$embedder" || return 1
    server=$(find "$embedder" -type f -name llama-server | head -n 1)
    # A system too old for the build says so here.
    [ -n "$server" ] && "$server" --version >/dev/null 2>&1 || return 1
    {
        # Behind whatever else the computer does: half of its cores, at a low priority.
        printf '%s\n' nice -n 10 "$server" -m "$embedder/embeddinggemma-2-Q8_0.gguf" --embedding --pooling mean -c 2048 -b 2048 -ub 2048 --host 127.0.0.1 --port 18439
        case $target in *darwin) printf '%s\n' -ngl 99 ;; *) printf '%s\n' -t $((($(getconf _NPROCESSORS_ONLN) + 1) / 2)) ;; esac
    } > "$embedder/server.args.new" && mv -f "$embedder/server.args.new" "$embedder/server.args"
}
# By itself it comes when two thirds of the memory hold the 2 GiB the server may take, as in the Docker installation.
if [ -z "$semantic" ]; then
    if [ "$(uname -s)" = Darwin ]; then memory=$(($(sysctl -n hw.memsize) / 1024)); else memory=$(awk '/^MemTotal/ {print $2}' /proc/meminfo); fi
    if [ "$shared" = 1 ]; then semantic=off; say "search goes by words: a shared library's room runs in the sandbox and starts no other program"
    elif [ -n "$embed_url" ] || [ $((memory * 2 / 3)) -ge 2097152 ]; then semantic=on
    else semantic=off; say "search goes by words: this computer has too little memory for search by meaning (--semantic on tries it)"; fi
fi
if [ $semantic = on ]; then
    if [ -n "$embed_url" ]; then
        {
            echo "export LIBRARY_EMBED_URL=$embed_url"
            echo "export LIBRARY_EMBED_MODEL=${embed_model:-embeddinggemma-2}"
        } >> "$envfile"
        . "$envfile"
        say "search goes by words and by meaning with the embedding server at $embed_url; the text of the documents and questions goes to it"
    elif get_embedder; then
        {
            echo "export LIBRARY_EMBED_URL=http://127.0.0.1:18439"
            echo "export LIBRARY_EMBED_MODEL=embeddinggemma-2-Q8_0@6ea3e3a"
            echo "export LIBRARY_EMBED_SERVER=\"$embedder/server.args\""
        } >> "$envfile"
        . "$envfile"
        say "search goes by words and by meaning; the room reads the documents for it in the background, on this computer only"
    else
        semantic=off
        say "search goes by words: the embedding server could not be set up; run this again to try once more"
    fi
fi

# Settings of your own (another embedding server, a judge, gate commands) go in the library's settings.env, one
# NAME=VALUE a line: the shell, the room and the librarian read it after these, and the installer never writes it.
# The programs inside a shared library's sandbox may write the library's folder, and what they wrote there must not be
# run by the owner's shell outside it, so a shared library's settings sit beside the owner's own.
settings=$library/settings.env
[ "$shared" = 1 ] && settings=$config_dir/$name.settings.env
echo "if [ -f \"$settings\" ]; then set -a; . \"$settings\"; set +a; fi" >> "$envfile"
# An account without a systemd of its own (a container, WSL without systemd) cannot keep the room running for it.
if [ $autostart = 1 ] && [ "$(uname -s)" != Darwin ] && ! systemctl --user show-environment >/dev/null 2>&1; then
    autostart=0
    say "this account has no systemd of its own, so the room does not start by itself here"
fi
if [ $autostart = 1 ]; then
    shared_env=
    [ "$shared" = 1 ] && shared_env=1
    # The room and the librarian read the same library with the same settings.
    plist_env() {
        echo '<key>EnvironmentVariables</key><dict>'
        echo "<key>LIBRARY_CONFIG</key><string>$library/library.json</string>"
        echo "<key>LIBRARY_DB</key><string>$library/library.sqlite3</string>"
        echo "<key>LIBRARY_ROOM_SOCKET</key><string>$library/rooms.sock</string>"
        [ -n "$shared_env" ] && echo "<key>LIBRARY_SHARED</key><string>1</string>"
        echo "<key>LIBRARY_CARE</key><string>1</string>"
        if [ $semantic = on ]; then
            echo "<key>LIBRARY_EMBED_URL</key><string>$LIBRARY_EMBED_URL</string>"
            echo "<key>LIBRARY_EMBED_MODEL</key><string>$LIBRARY_EMBED_MODEL</string>"
            [ -z "${LIBRARY_EMBED_SERVER:-}" ] || echo "<key>LIBRARY_EMBED_SERVER</key><string>$LIBRARY_EMBED_SERVER</string>"
        fi
        echo '</dict>'
    }
    # launchd has no file of settings to read, so a shell reads settings.env before it starts the program.
    with_settings() {
        printf '<string>/bin/sh</string><string>-c</string><string>%s</string><string>%s</string>' \
            'if [ -f "$0" ]; then set -a; . "$0"; set +a; fi; exec "$@"' "$settings"
    }
    unit_env() {
        echo "Environment=LIBRARY_CONFIG=$library/library.json"
        echo "Environment=LIBRARY_DB=$library/library.sqlite3"
        echo "Environment=LIBRARY_ROOM_SOCKET=$library/rooms.sock"
        [ -n "$shared_env" ] && echo "Environment=LIBRARY_SHARED=1"
        echo "Environment=LIBRARY_CARE=1"
        if [ $semantic = on ]; then
            echo "Environment=LIBRARY_EMBED_URL=$LIBRARY_EMBED_URL"
            echo "Environment=LIBRARY_EMBED_MODEL=$LIBRARY_EMBED_MODEL"
            [ -z "${LIBRARY_EMBED_SERVER:-}" ] || echo "Environment=LIBRARY_EMBED_SERVER=$LIBRARY_EMBED_SERVER"
        fi
        echo "EnvironmentFile=-$settings"
        echo "MemoryMax=$memory_limit"
    }
    if [ "$(uname -s)" = Darwin ]; then
        mkdir -p "$(dirname "$agent")"
        {
            echo '<?xml version="1.0" encoding="UTF-8"?>'
            echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
            echo '<plist version="1.0"><dict>'
            echo "<key>Label</key><string>$label</string>"
            echo "<key>ProgramArguments</key><array>$(with_settings)<string>$bin/benedict</string><string>room</string><string>serve</string></array>"
            plist_env
            echo '<key>RunAtLoad</key><true/><key>KeepAlive</key><true/>'
            echo '</dict></plist>'
        } > "$agent"
        launchctl unload "$agent" 2>/dev/null || true
        launchctl load "$agent"
        if [ $librarian = on ]; then
            {
                echo '<?xml version="1.0" encoding="UTF-8"?>'
                echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
                echo '<plist version="1.0"><dict>'
                echo "<key>Label</key><string>$keeper_label</string>"
                printf '<key>ProgramArguments</key><array>%s<string>%s</string>' "$(with_settings)" "$bin/benedict"
                for a in $keeper_args; do printf '<string>%s</string>' "$a"; done
                echo '</array>'
                plist_env
                echo '<key>RunAtLoad</key><true/><key>KeepAlive</key><true/>'
                echo '</dict></plist>'
            } > "$keeper_agent"
            launchctl unload "$keeper_agent" 2>/dev/null || true
            launchctl load "$keeper_agent"
        elif [ -f "$keeper_agent" ]; then
            launchctl unload "$keeper_agent" 2>/dev/null || true; rm -f "$keeper_agent"
        fi
    else
        mkdir -p "$(dirname "$unit")"
        {
            echo '[Unit]'
            echo "Description=Benedict room service ($name)"
            echo
            echo '[Service]'
            unit_env
            echo "ExecStart=$bin/benedict room serve"
            echo 'Restart=on-failure'
            echo
            echo '[Install]'
            echo 'WantedBy=default.target'
        } > "$unit"
        if [ $librarian = on ]; then
            {
                echo '[Unit]'
                echo "Description=Benedict librarian ($name)"
                echo "After=$unit_name"
                echo
                echo '[Service]'
                unit_env
                echo "ExecStart=$bin/benedict $keeper_args"
                # It ends well after its last planned cycle, and goes on with the next ones.
                echo 'Restart=always'
                echo
                echo '[Install]'
                echo 'WantedBy=default.target'
            } > "$keeper_unit"
        elif [ -f "$keeper_unit" ]; then
            systemctl --user disable --now "$keeper_name" 2>/dev/null || true; rm -f "$keeper_unit"
        fi
        systemctl --user daemon-reload
        systemctl --user enable "$unit_name"
        # Restart, not start: after an upgrade the room runs the new program.
        systemctl --user restart "$unit_name"
        if [ $librarian = on ]; then
            systemctl --user enable "$keeper_name"
            systemctl --user restart "$keeper_name"
        fi
    fi
    say "the room service ($name) is running and starts at login (--no-autostart to leave it to you)"
    [ $librarian = off ] || say "the librarian ($name) keeps the library once a day (--librarian off to leave it out)"
fi
# The other libraries of the account run the same program: when it was replaced, their running rooms and librarians
# restart with the new one, since a room whose program file was replaced cannot start its gate's commands.
restarted=
if [ $replaced = 1 ] && [ "$(uname -s)" = Darwin ]; then
    for p in "$HOME"/Library/LaunchAgents/library.benedict.*.plist; do
        [ -f "$p" ] && [ "$p" != "$agent" ] && [ "$p" != "$keeper_agent" ] &&
            grep -qF "<string>$bin/benedict</string>" "$p" && launchctl list "$(basename "$p" .plist)" >/dev/null 2>&1 || continue
        launchctl unload "$p" 2>/dev/null || true
        launchctl load "$p"
        restarted="$restarted $(basename "$p" .plist)"
    done
elif [ $replaced = 1 ] && systemctl --user show-environment >/dev/null 2>&1; then
    for u in "$HOME"/.config/systemd/user/benedict-*.service; do
        n=$(basename "$u")
        [ -f "$u" ] && [ "$n" != "$unit_name" ] && [ "$n" != "$keeper_name" ] &&
            grep -qF "ExecStart=$bin/benedict " "$u" && systemctl --user is-active --quiet "$n" || continue
        systemctl --user restart "$n"
        restarted="$restarted ${n%.service}"
    done
fi
[ -z "$restarted" ] || say "restarted with the new program:$restarted"
# The hook finds the first library's settings file, so the plugin comes with that library.
if [ "$name" = library ] && [ "$hooks" = 1 ]; then
    add_plugin claude install "Claude Code" uninstall || true
    if add_plugin codex add Codex remove; then say "Codex runs the hook after you review it: type /hooks in Codex and trust it"; fi
fi
say "Benedict $installed is ready in $bin"
if [ "$name" = library ]; then
    say "open a new shell or run: . $envfile"
else
    say "use this library in a shell with: . $envfile"
fi
if [ "$shared" = 1 ]; then
    say "a shared library: its room runs in the sandbox; give each caller a pass with: benedict gate pass add NAME"
    say "settings of your own go in $settings, which the programs inside the sandbox cannot write"
fi
if [ $autostart = 1 ]; then
    say "then: benedict search WORDS / benedict read PAGE.md"
else
    say "start the room: benedict room serve   then: benedict search WORDS / benedict read PAGE.md"
fi
