#!/bin/sh
# Claude Code starts hooks with the environment of the program that opened it, which may not have read the profile.
# The one-line installer keeps the library's settings in this file; an environment that already names a library wins.
settings="${XDG_CONFIG_HOME:-$HOME/.config}/benedict/env"
if [ -z "${LIBRARY_CONFIG:-}" ] && [ -f "$settings" ]; then . "$settings"; fi
# A plugin can outlive the program; a hook without it stays silent.
command -v benedict >/dev/null 2>&1 || exit 0
exec benedict hook
