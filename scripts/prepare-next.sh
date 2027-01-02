#!/usr/bin/env bash
# Install a source-built candidate with isolated config and cache. No shell hooks.
set -euo pipefail
umask 077
src=${1:-target/release/blueberry}
dest=${2:-"$HOME/.local/opt/blueberry-next"}
if [[ ! -x "$src" || -e "$dest" || -L "$dest" ]]; then
    printf 'Expected an executable and an unused destination: %s %s\n' "$src" "$dest" >&2
    exit 1
fi
mkdir -p -- "$(dirname -- "$dest")"
mkdir -- "$dest"
mkdir -- "$dest/config" "$dest/cache"
install -m 700 -- "$src" "$dest/blueberry-next"
cmp -- "$src" "$dest/blueberry-next"
cat >"$dest/config/config.toml" <<'TOML'
schema_version = 2
[quick_fix]
observe = false
[history]
record = false
native = false
TOML
"$dest/blueberry-next" config check
shells=(bash zsh fish)
if "$dest/blueberry-next" doctor --shell pwsh --json | grep -Eq '"automatic_supported"[[:space:]]*:[[:space:]]*true'; then
    shells+=(pwsh)
fi
for shell in "${shells[@]}"; do
    cat >"$dest/launch-$shell" <<'LAUNCH'
#!/bin/sh
set -eu
root=$(CDPATH='' cd -P -- "$(dirname -- "$0")" && pwd)
shell=${0##*/launch-}
case "$shell" in
    bash|zsh|fish|pwsh) ;;
    *) exit 2 ;;
esac
if [ "$shell" = fish ] && ! command -v fish >/dev/null 2>&1 && [ -x "$root/private/bin/fish" ]; then
    shell="$root/private/bin/fish"
    # Use the private editor without loading unrelated system Fish files.
    # Keep caller arguments intact. clap rejects a repeated boolean flag.
    add_no_profile=1
    for option in "$@"; do
        if [ "$option" = --no-profile ]; then
            add_no_profile=0
            break
        fi
    done
    if [ "$add_no_profile" = 1 ]; then
        set -- --no-profile "$@"
    fi
fi
exec "$root/blueberry-next" run --integration enhanced --shell "$shell" "$@"
LAUNCH
    chmod 700 "$dest/launch-$shell"
done
sha256sum -- "$dest/blueberry-next"
