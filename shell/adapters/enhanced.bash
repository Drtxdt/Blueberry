# Sourced only inside a session started by blueberry run.
_blueberry_edit() {
    local line=$READLINE_LINE point=$READLINE_POINT reply
    [[ $line != *$'\n'* && $line != *$'\t'* ]] || return 0
    if [[ -n ${_blueberry_env-} ]]; then
        reply=$(printf '%s' "$line" | "$BLUEBERRY_BIN" __editor "$1" "$point" live)
        builtin blueberry_line
    else
        reply=$({ printf '%s\0' "$line"; compgen -A alias; printf '\0'; compgen -A function; printf '\0'; compgen -A builtin; } | "$BLUEBERRY_BIN" __editor "$1" "$point") || return 0
    fi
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

# PROMPT_COMMAND runs only at the primary Bash prompt. The Readline hook
# disarms on terminal handoff, before a command or nested read can own it.
_blueberry_prompt() {
    local saved=$? key value data= names= IFS=' '
    [[ -p $_blueberry_in ]] || return "$saved"
    for key in @SESSION_KEYS@; do
        value=${!key-}
        [[ $value != *[[:cntrl:]]* ]] || value=''
        data+=$'\t'"$value"
    done
    if [[ $data != "$_blueberry_env" ]]; then
        printf 'env%s\0' "$data" > "$_blueberry_in"
        _blueberry_env=$data
    fi
    local fns builtin_names exported
    fns=$(compgen -A function)
    builtin_names=$(compgen -A builtin)
    exported=$(compgen -A export)
    names="${!BASH_ALIASES[*]}"$'\t'"${fns//$'\n'/ }"$'\t'"${builtin_names//$'\n'/ }"$'\t'"${exported//$'\n'/ }"
    if [[ $names != "$_blueberry_names" && $names != *$'\n'* ]]; then
        printf 'shell\t%s\0' "$names" > "$_blueberry_in"
        _blueberry_names=$names
    fi
    builtin blueberry_line
    return "$saved"
}
if [[ @AUTO@ == 1 ]]; then
    _blueberry_dir=${BLUEBERRY_EDITOR_SOCKET%/*}
    if [[ -f $_blueberry_dir/readline.so && -p $_blueberry_dir/overlay.in && $- == *i* ]] &&
        enable -f "$_blueberry_dir/readline.so" blueberry_line; then
        _blueberry_in=$_blueberry_dir/overlay.in
        if (( BASH_VERSINFO[0] > 5 || BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1 )); then
            PROMPT_COMMAND+=(_blueberry_prompt)
        else
            PROMPT_COMMAND=${PROMPT_COMMAND:+$PROMPT_COMMAND$'\n'}_blueberry_prompt
        fi
    else
        printf 'Blueberry: GNU Readline helper unavailable. Use the manual menu key or --integration native.\n' >&2
    fi
fi

if [[ $BLUEBERRY_BIN == */blueberry-next ]] && ! command -v blueberry-next >/dev/null 2>&1; then
    blueberry-next() { "$BLUEBERRY_BIN" "$@"; }
fi
