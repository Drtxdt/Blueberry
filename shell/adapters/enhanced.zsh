# Keep tab, completion plugins and the main editor map intact.
typeset -gi _bb_seq=0 _bb_active=0 _bb_fd=-1 _bb_pt=-1
typeset -g _bb_last='' _bb_post='' _bb_pending=''
_bb_close() {
    [[ $POSTDISPLAY == "$_bb_post" ]] && POSTDISPLAY=''
    _bb_post=''
    _bb_active=0
}
_bb_manual() {
    emulate -L zsh
    local before=$BUFFER point=$CURSOR result pos
    (( ++_bb_seq ))
    _bb_close
    result=$({ print -rn -- "$before"$'\0'; print -rl -- ${(k)aliases}; print -rn -- $'\0'; print -rl -- ${(k)functions}; } | "$BLUEBERRY_BIN" __editor "$1" "$point") || return 0
    pos=${result%%$'\t'*}
    if [[ $result == *$'\t'* && $pos == <-> && $before == "$BUFFER" && $point == $CURSOR ]]; then
        BUFFER=${result#*$'\t'}
        CURSOR=$pos
        _bb_last=$BUFFER _bb_pt=$CURSOR
    fi
    # Alternate-screen restore plus a pending SIGWINCH can leave ZLE's
    # incremental display cache out of sync (only the inserted suffix was
    # visible under tmux). Force the builtin to redraw the complete buffer.
    zle .redisplay
}
_bb_open_menu() { _bb_manual menu }
_bb_open_hub() { _bb_manual hub }
zle -N _bb_open_menu
zle -N _bb_open_hub
_bb_bind() {
    if [[ $(bindkey "$1") == *' undefined-key' ]]; then
        bindkey "$1" "$2"
    else
        print -u2 -- 'Blueberry: key already bound. Change [unix] in config.toml.'
    fi
}
_bb_bind $'\e[@TRIGGER@~' _bb_open_menu
_bb_bind $'\e[@HUB@~' _bb_open_hub
unfunction _bb_bind

_bb_send() {
    (( _bb_fd >= 0 )) || return 0
    (( ++_bb_seq ))
    print -rn -u $_bb_fd -- "$1"$'\t'"$_bb_seq"$'\t'"$CURSOR"$'\t'"$PWD"$'\t'"$BUFFER"$'\n' || _bb_close
}
_bb_redraw() {
    # A single paste can issue a redraw hook per byte. Invalidate the
    # previous request, then defer parsing and copying until the last key.
    if (( PENDING || KEYS_QUEUED_COUNT )); then
        (( ++_bb_seq ))
        (( _bb_active )) && _bb_close
        _bb_pt=-1
        return 0
    fi
    emulate -L zsh
    [[ $_bb_last == "$BUFFER" && $_bb_pt == $CURSOR ]] && return 0
    _bb_close
    _bb_last=$BUFFER _bb_pt=$CURSOR
    (( ++_bb_seq ))
    [[ -n $BUFFER && -z $POSTDISPLAY && $KEYMAP != vicmd && $BUFFER != *[[:cntrl:]]* && $PWD != *[[:cntrl:]]* ]] || return 0
    _bb_send auto
}
_bb_ready() {
    emulate -L zsh
    local packet chunk
    local -a fields
    # One bounded read per readiness event. A stream read may contain
    # part of a UTF-8 character, several replies, or both.
    if ! sysread -i "$1" -s 16384 chunk; then
        zle -F $1
        _bb_fd=-1
        _bb_close
        return 0
    fi
    _bb_pending+=$chunk
    [[ $_bb_pending == *$'\n'* ]] || return 0
    packet=${_bb_pending%$'\n'*}
    _bb_pending=${_bb_pending##*$'\n'}
    # Requests and replies are ordered. Earlier frames cannot belong
    # to the newest revision, even when the editor now has the same text.
    packet=${packet##*$'\n'}
    fields=("${(@ps:\t:)packet}")
    [[ $fields[1] == $_bb_seq && $BUFFER == "$_bb_last" && $CURSOR == $_bb_pt ]] || return 0
    _bb_close
    if [[ $fields[2] == edit && $fields[3] == <-> ]]; then
        BUFFER=$fields[4] CURSOR=$fields[3]
        _bb_last=$BUFFER _bb_pt=$CURSOR
    elif [[ $fields[2] == list && -z $POSTDISPLAY && $KEYMAP != vicmd ]]; then
        _bb_active=1
        _bb_post=$'\n'"${(F)fields[3,-1]}"
        POSTDISPLAY=$_bb_post
    fi
    zle -R
}
# Install dispatchers before ZLE reads a key. Switching keymaps from the
# asynchronous fd callback is too late for the already pending first key.
_bb_dispatch() {
    emulate -L zsh
    local key=$KEYS original=${_bb_original[$KEYS]}
    if (( _bb_active )); then
        if [[ "$BUFFER" != "$_bb_last" || $CURSOR != $_bb_pt ]]; then
            _bb_close
            return 0
        fi
        case ${_bb_action[$key]} in
            skip) (( ++_bb_seq )); _bb_close; zle -R ;;
            *) _bb_send "${_bb_action[$key]}" ;;
        esac
    elif [[ -n $original && $original != undefined-key ]]; then
        zle "$original" -w
    else
        zle beep
    fi
}
_bb_finish() { (( ++_bb_seq )); _bb_close; _bb_pt=-1 }
_bb_key() {
    local mapping=$(bindkey "$1")
    _bb_original[$1]=${mapping##* }
    _bb_action[$1]=$2
    bindkey "$1" _bb_dispatch
}
if [[ @AUTO@ == 1 && $(bindkey '^M') == *' accept-line' && $(bindkey '^J') == *' accept-line' ]] &&
   zmodload zsh/net/socket zsh/system zsh/zleparameter && zsocket "$BLUEBERRY_EDITOR_SOCKET"; then
    _bb_fd=$REPLY
    typeset -gA _bb_original _bb_action
    zle -N _bb_ready
    zle -F -w $_bb_fd _bb_ready
    zle -N _bb_dispatch
    _bb_key $'\r' take
    _bb_key $'\n' take
    _bb_key $'\e[B' next
    _bb_key $'\e[A' prev
    _bb_key $'\eOB' next
    _bb_key $'\eOA' prev
    [[ $(bindkey $'\e') == *' undefined-key' ]] && _bb_key $'\e' skip
    autoload -Uz add-zle-hook-widget
    if (( ${+widgets[zle-line-pre-redraw]} )); then
        add-zle-hook-widget line-pre-redraw _bb_redraw
    else
        zle -N zle-line-pre-redraw _bb_redraw
    fi
    add-zle-hook-widget line-finish _bb_finish
fi

if [[ $BLUEBERRY_BIN == */blueberry-next ]] && ! command -v blueberry-next >/dev/null 2>&1; then
    blueberry-next() { "$BLUEBERRY_BIN" "$@"; }
fi
