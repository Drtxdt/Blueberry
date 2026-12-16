# Sourced only inside a session started by blueberry run.
_blueberry_edit() {
    local line=$READLINE_LINE point=$READLINE_POINT reply
    [[ $line != *$'\n'* && $line != *$'\t'* ]] || return 0
    reply=$({ printf '%s\0' "$line"; compgen -A alias; printf '\0'; compgen -A function; } | "$BLUEBERRY_BIN" __editor "$1" "$point") || return 0
    [[ $READLINE_LINE == "$line" && $READLINE_POINT == "$point" &&
       $reply == *$'\t'* && ${reply%%$'\t'*} =~ ^[0-9]+$ ]] || return 0
    READLINE_LINE=${reply#*$'\t'}
    READLINE_POINT=${reply%%$'\t'*}
}
_blueberry_bind() {
    local seq="\e[$1~" current
    current=$(bind -p; bind -s; bind -X)
    if [[ $current == *"\"$seq\":"* ]]; then
        printf 'Blueberry: %s already bound. Change [unix] in config.toml.\n' "$seq" >&2
        return
    fi
    bind -x "\"$seq\":_blueberry_edit $2"
}
_blueberry_bind @TRIGGER@ menu
_blueberry_bind @HUB@ hub
unset -f _blueberry_bind

if [[ $BLUEBERRY_BIN == */blueberry-next ]] && ! command -v blueberry-next >/dev/null 2>&1; then
    blueberry-next() { "$BLUEBERRY_BIN" "$@"; }
fi
