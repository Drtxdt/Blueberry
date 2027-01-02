# Only the shell owns BUFFER. Keep the previous bindings as fallbacks.
typeset -gi _bb_seq=0 _bb_active=0 _bb_fd=-1 _bb_pt=-1 _bb_watch=0 _bb_drawn=-1 _bb_point=0
typeset -g _bb_edit=''
typeset -g _bb_last='' _bb_dir='' _bb_post='' _bb_pending='' _bb_env='' _bb_names='' _bb_size=''
typeset -ga _bb_marks
# ZLE moves the highlighted ranges when BUFFER changes. Removing the exact
# strings from the previous redraw leaves stale colors on every keystroke.
typeset -gi _bb_memo=0
autoload -Uz is-at-least
is-at-least 5.9 && _bb_memo=1
_bb_unpaint() {
    (( $#_bb_marks && $#region_highlight )) || return 0
    if (( _bb_memo )); then
        region_highlight=( "${(@)region_highlight:#*' memo=blueberry'}" )
        return 0
    fi
    # Before 5.9 memo is not supported. Match the entire contiguous run of
    # POSTDISPLAY styles, ignoring only the P-prefixed numeric coordinates.
    # A plugin can add marks on either side or replace the whole array.
    local -a marks=( "$region_highlight[@]" ) frame
    local -i n=$#_bb_marks i
    local coords='P<-> <-> '
    local styles="${(F)${(@)_bb_marks#${~coords}}}"
    for (( i=$#marks-n+1; i>0; --i )); do
        [[ $marks[i] == P<->' '<->' '* ]] || continue
        frame=( "${(@)marks[i,i+n-1]}" )
        if [[ ${(F)frame#${~coords}} == "$styles" ]]; then
            marks[i,i+n-1]=()
            region_highlight=( "$marks[@]" )
            return 0
        fi
    done
    return 0
}
_bb_close() {
    [[ -n $_bb_post && $POSTDISPLAY == "$_bb_post" ]] && POSTDISPLAY=''
    (( $#_bb_marks )) && _bb_unpaint
    _bb_forget
}
_bb_forget() {
    _bb_marks=()
    _bb_post=''
    _bb_active=0
    _bb_edit=''
    _bb_drawn=-1
    _bb_watch=0
}
_bb_manual() {
    emulate -L zsh
    local before=$BUFFER point=$CURSOR result pos
    (( ++_bb_seq ))
    _bb_close
    if (( _bb_fd >= 0 )); then
        result=$(print -rn -- "$before" | "$BLUEBERRY_BIN" __editor "$1" "$point" live) || return 0
    else
        result=$({ print -rn -- "$before"$'\0'; print -rl -- ${(k)aliases}; print -rn -- $'\0'; print -rl -- ${(k)functions}; print -rn -- $'\0'; print -rl -- ${(k)builtins}; } | "$BLUEBERRY_BIN" __editor "$1" "$point") || return 0
    fi
    pos=${result%%$'\t'*}
    if [[ $result == *$'\t'* && $pos == <-> && $before == "$BUFFER" && $point == $CURSOR ]]; then
        BUFFER=${result#*$'\t'}
        CURSOR=$pos
    fi
    _bb_last=$BUFFER _bb_pt=$CURSOR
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

# Autosuggestions can append POSTDISPLAY to BUFFER. Clear our own overlay
# before any of its acceptance widgets run, preserving normal ghost completion.
_bb_guard() {
    if (( _bb_active )); then
        (( ++_bb_seq ))
        _bb_close
    fi
    zle "_bb_saved_$WIDGET" -w -- "$@"
}
_bb_suggest() {
    # An asynchronous history search may finish after our menu was drawn.
    # It can still update normal ghost text whenever the menu is closed.
    if (( _bb_active )) && [[ $BUFFER == "$_bb_last" && $CURSOR == $_bb_pt ]]; then
        return 0
    fi
    zle _bb_saved_suggest -w -- "$@"
}
# zsh-syntax-highlighting can synchronously traverse every inherited Windows
# directory to classify each partial word. Short-circuit only its simple
# command classification in this WSL editor. Never change PATH, hash or
# command resolution. Preserve shell-defined names and completed fallbacks.
_bb_fast_type() {
    if [[ -n $BUFFER && -n $1 && $1 != *[^a-zA-Z0-9_+-]* ]] &&
        (( ! (${2-1} && ${+aliases[(e)$1]}) && ! ${+functions[(e)$1]} &&
           ! ${+builtins[(e)$1]} && ! ${reswords[(Ie)$1]} )); then
        local dir
        for dir in "$path[@]"; do
            [[ $dir == /* && $dir != /mnt/* ]] || continue
            if [[ -x $dir/$1 && -f $dir/$1 ]]; then
                REPLY=command
                return 0
            fi
        done
        if [[ $BUFFER == "$1" ]]; then
            REPLY=none
            return 0
        fi
    fi
    _bb_previous_type "$@"
}
_bb_sync() {
    emulate -L zsh
    (( _bb_fd >= 0 )) || return 0
    local key v data='' widget
    if (( ${+widgets[autosuggest-accept]} )); then
        if [[ -n $widgets[autosuggest-suggest] && -z $widgets[_bb_saved_suggest] ]]; then
            zle -A autosuggest-suggest _bb_saved_suggest
            zle -N autosuggest-suggest _bb_suggest
        fi
        for widget in $ZSH_AUTOSUGGEST_ACCEPT_WIDGETS $ZSH_AUTOSUGGEST_PARTIAL_ACCEPT_WIDGETS \
            $ZSH_AUTOSUGGEST_EXECUTE_WIDGETS autosuggest-accept autosuggest-partial-accept autosuggest-execute; do
            [[ -n ${widgets[$widget]} && -z ${widgets[_bb_saved_$widget]} ]] || continue
            zle -A "$widget" "_bb_saved_$widget"
            zle -N "$widget" _bb_guard
            ZSH_AUTOSUGGEST_IGNORE_WIDGETS+=("$widget")
        done
    fi
    for key in @SESSION_KEYS@; do
        v=${(P)key}
        [[ $v == *[[:cntrl:]]* ]] && v=''
        data+=$'\t'"$v"
    done
    if [[ $data != "$_bb_env" && $#data -lt 30000 ]]; then
        print -r -u $_bb_fd -- "env$data" && _bb_env=$data
    fi
    local -a a f b e
    a=(${(k)aliases}) f=(${(k)functions}) b=(${(k)builtins}) e=(${(k)parameters[(R)*export*]})
    data="${(j: :)a}"$'\t'"${(j: :)f}"$'\t'"${(j: :)b}"$'\t'"${(j: :)e}"
    if [[ $data != "$_bb_names" && $#data -lt 30000 && $data != *$'\n'* && $data != *$'\r'* ]]; then
        print -r -u $_bb_fd -- "shell"$'\t'"$data" && _bb_names=$data
    fi
    return 0
}
_bb_send() {
    (( _bb_fd >= 0 )) || return 0
    (( ++_bb_seq ))
    _bb_dir=$PWD
    if [[ $_bb_size != "$COLUMNS:$LINES" ]]; then
        print -r -u $_bb_fd -- size$'\t'$COLUMNS$'\t'$LINES
        _bb_size="$COLUMNS:$LINES"
    fi
    [[ $1 == auto || $1 == next || $1 == prev ]] && _bb_watch=$_bb_seq || _bb_watch=0
    print -r -u $_bb_fd -- "$1"$'\t'"$_bb_seq"$'\t'"$CURSOR"$'\t'"$PWD"$'\t'"$BUFFER" || _bb_close
}
_bb_redraw() {
    if (( PENDING || KEYS_QUEUED_COUNT )); then
        # A queued key can arrive while the fd widget is finishing its
        # redraw. Keep the visible selection until the buffer really changes.
        if (( _bb_active )) && [[ $_bb_last == "$BUFFER" && $_bb_pt == $CURSOR ]]; then
            return 0
        fi
        (( ++_bb_seq ))
        (( _bb_active )) && _bb_close
        _bb_pt=-1
        return 0
    fi
    emulate -L zsh
    if [[ $_bb_last == "$BUFFER" && $_bb_pt == $CURSOR && $_bb_size == "$COLUMNS:$LINES" && $KEYMAP != vicmd ]]; then
        if (( _bb_active )) && [[ $POSTDISPLAY != "$_bb_post" ]]; then
            POSTDISPLAY=$_bb_post
            _bb_unpaint
            region_highlight+=("$_bb_marks[@]")
        fi
        return 0
    fi
    _bb_close
    _bb_last=$BUFFER _bb_pt=$CURSOR
    (( ++_bb_seq ))
    [[ -n $BUFFER && $KEYMAP != vicmd && $#BUFFER -lt 8192 && $BUFFER != *[[:cntrl:]]* && $PWD != *[[:cntrl:]]* ]] || return 0
    _bb_send auto
}
_bb_ready() {
    emulate -L zsh
    local packet chunk
    local -a fields packets
    if ! sysread -i "$1" -s 32768 chunk; then
        zle -F $1
        _bb_fd=-1
        _bb_close
        return 0
    fi
    # Split once. Pattern removal from the end of a long, multibyte ZLE
    # frame otherwise retries the match at each character.
    _bb_pending+=$chunk
    packets=("${(@f)_bb_pending}")
    if [[ $chunk[-1] == $'\n' ]]; then
        _bb_pending=''
    else
        _bb_pending=$packets[-1]
        packets[-1]=()
    fi
    for packet in "$packets[@]"; do
        [[ -n $packet ]] || continue
        fields=("${(@ps:\t:)packet}")
        [[ $fields[1] == $_bb_seq && $_bb_dir == "$PWD" && $BUFFER == "$_bb_last" && $CURSOR == $_bb_pt && $KEYMAP != vicmd ]] || continue
        if [[ $fields[2] == refresh ]]; then
            (( _bb_watch == _bb_seq )) && _bb_send auto
            continue
        fi
        local watch=$_bb_watch
        _bb_close
        _bb_watch=$watch
        if [[ $fields[2] == edit && $fields[3] == <-> ]]; then
            BUFFER=$fields[4] CURSOR=$fields[3]
            _bb_last=$BUFFER _bb_pt=$CURSOR
        elif [[ $fields[2] == list && $fields[3] == <-> ]]; then
            _bb_drawn=$_bb_seq _bb_point=$fields[3] _bb_edit=$fields[4]
            _bb_active=1
            _bb_post=$'\n'"${(F)fields[6,-1]}"
            POSTDISPLAY=$_bb_post
            if [[ -z $PREDISPLAY && -n $fields[5] ]]; then
                _bb_marks=("${(@s:;:)fields[5]}")
                (( _bb_memo )) && _bb_marks=( "${(@)_bb_marks/%/ memo=blueberry}" )
                region_highlight+=("$_bb_marks[@]")
            fi
        fi
        zle -R
    done
}
_bb_dispatch() {
    emulate -L zsh
    local key=$KEYS original=${_bb_original[$KEYS]}
    if (( _bb_active )) && [[ $_bb_dir == "$PWD" && $BUFFER == "$_bb_last" && $CURSOR == $_bb_pt ]]; then
        case ${_bb_action[$key]} in
            take)
                # Apply an already displayed edit before the next keystroke.
                # Do not wait for a socket round trip on quick Tab + typing.
                if (( _bb_drawn == _bb_seq )); then
                    _bb_send accepted
                    BUFFER=$_bb_edit CURSOR=$_bb_point
                    _bb_last=$BUFFER _bb_pt=$CURSOR
                    _bb_close
                else
                    _bb_send take
                fi
                ;;
            skip) (( ++_bb_seq )); _bb_close; zle -R ;;
            *) _bb_send "${_bb_action[$key]}" ;;
        esac
    elif [[ -n $original && $original != undefined-key ]]; then
        zle "$original" -w
    else
        zle beep
    fi
}
# A normal key passes through both plugins. While the tty already has
# more input, those same wrappers skip suggestions and highlighting but
# still request a full redisplay for each character. Only bypass those
# intermediate calls for the known chain ending in ZLE's builtin insert.
# Never substitute the builtin for a user's own edit widget.
_bb_insert() {
    if (( PENDING > 0 && ! REGION_ACTIVE && ! ${+NUMERIC} )) &&
       [[ $KEYMAP == (main|emacs|viins) && $#KEYS == 1 && $KEYS != [[:cntrl:]] ]]; then
        zle .self-insert -- "$@"
    else
        _zsh_autosuggest_bound_1_self-insert "$@"
    fi
}
_bb_start_insert() {
    emulate -L zsh
    # SIGINT can skip line-finish. A history key or widget may restore the
    # entire cancelled line before the first redraw. Retire its selection
    # and any replies without touching this edit's highlights or ghost text.
    (( ++_bb_seq ))
    _bb_last='' _bb_pt=-1
    _bb_forget
    local outer=_zsh_autosuggest_bound_1_self-insert
    local saved=autosuggest-orig-1-self-insert
    [[ $widgets[self-insert] == user:$outer &&
       $widgets[$saved] == user:_zsh_highlight_widget_orig-*-self-insert ]] || return 0
    local inner=${widgets[$saved]#user:}
    local -a call
    call=( ${(z)functions[$outer]} )
    [[ $#call == 3 && $call[1] == _zsh_autosuggest_widget_modify &&
       $call[2] == $saved && $call[3] == '$@' ]] || return 0
    call=( ${(z)functions[$inner]} )
    [[ $#call == 4 && $call[1] == _zsh_highlight_call_widget &&
       $call[2] == .self-insert && $call[3] == -- && $call[4] == '"$@"' ]] || return 0
    # ZLE skips line-finish on a signal interrupt. Restore before any
    # precmd plugin tries to wrap the previous line's temporary widget.
    if [[ $precmd_functions[1] != _bb_restore_insert ]]; then
        precmd_functions=(_bb_restore_insert "${(@)precmd_functions:#_bb_restore_insert}")
    fi
    zle -N self-insert _bb_insert
}
_bb_restore_insert() {
    if [[ $widgets[self-insert] == user:_bb_insert ]]; then
        zle -N self-insert _zsh_autosuggest_bound_1_self-insert
    fi
}
_bb_finish() {
    _bb_restore_insert
    (( ++_bb_seq ))
    _bb_close
    _bb_pt=-1
}
_bb_key() {
    local mapping=$(bindkey "$1")
    _bb_original[$1]=${mapping##* }
    _bb_action[$1]=$2
    bindkey "$1" _bb_dispatch
}
if [[ @AUTO@ == 1 && $(bindkey '^M') == *' accept-line' && $(bindkey '^J') == *' accept-line' ]] &&
   zmodload zsh/net/socket zsh/system zsh/zleparameter && zsocket "$BLUEBERRY_EDITOR_SOCKET"; then
    _bb_fd=$REPLY
    if [[ -n $WSL_DISTRO_NAME && :$PATH == *:/mnt/* ]] &&
       (( ${+functions[_zsh_highlight_main__type]} && ! ${+functions[_bb_previous_type]} )); then
        functions -c _zsh_highlight_main__type _bb_previous_type &&
            functions -c _bb_fast_type _zsh_highlight_main__type
    fi
    typeset -gA _bb_original _bb_action
    zle -N _bb_ready
    zle -F -w $_bb_fd _bb_ready
    zle -N _bb_dispatch
    _bb_key $'\r' take
    _bb_key $'\n' take
    _bb_key $'\t' take
    _bb_key $'\e[B' next
    _bb_key $'\e[A' prev
    _bb_key $'\eOB' next
    _bb_key $'\eOA' prev
    [[ $(bindkey $'\e') == *' undefined-key' ]] && _bb_key $'\e' skip
    autoload -Uz add-zle-hook-widget add-zsh-hook
    add-zsh-hook precmd _bb_sync
    if (( ${+widgets[zle-line-pre-redraw]} )); then
        add-zle-hook-widget line-pre-redraw _bb_redraw
    else
        zle -N zle-line-pre-redraw _bb_redraw
    fi
    add-zle-hook-widget line-init _bb_start_insert
    add-zle-hook-widget line-finish _bb_finish
elif [[ @AUTO@ == 1 ]]; then
    print -u2 -- 'Blueberry: automatic menu unavailable (Enter binding or ZLE socket). Use the configured manual menu key.'
fi

if [[ $BLUEBERRY_BIN == */blueberry-next ]] && ! command -v blueberry-next >/dev/null 2>&1; then
    blueberry-next() { "$BLUEBERRY_BIN" "$@"; }
fi
