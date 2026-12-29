# The result is data. Never evaluate returned text as a shell command.
# Use one named pipeline producer for manual menus. Fetch both editor
# fields and the live names on every invocation. Keep commandline's final
# newline intact so the client can reject even a trailing empty line.
function __blueberry_capture
    begin
        commandline -C
        commandline -b
        printf '\0\0'
        functions --names
        printf '\0'
        builtin -n
    end
end

# commandline prints one final newline. Fish's normal splitting preserves
# any extra empty line in the buffer. string collect would discard it and
# let an old single-line reply replace a multiline edit at the same cursor.
function __blueberry_matches
    set -l before (commandline -C; commandline -b)
    set -q before[2]; and not set -q before[3]
    and test "$before[1]" = "$argv[1]"
    and test "$before[2]" = "$argv[2]"
end

function __blueberry_edit
    test -n "$__blueberry_in"; or return
    # Stream Fish's own cursor and buffer into the foreground client.
    # The reply echoes the original snapshot only when a row was accepted.
    set -l response
    if test @AUTO@ = 1
        __blueberry_clear
    end
    if set -q __blueberry_env
        # A widget can replace a function without a prompt. Send fresh
        # names with this edit and keep the prompt's cache independent.
        set response (begin
            commandline -C
            commandline -b
            printf '\0'
            __blueberry_live_names
        end | "$BLUEBERRY_BIN" __editor "$argv[1]" fish live "$fish_pid")
    else
        set response (__blueberry_capture | "$BLUEBERRY_BIN" __editor "$argv[1]" fish snapshot "$fish_pid")
    end
    set -l redraw 0
    if set -q response[1]; and not set -q response[2]
        set -l reply (string split \t -- "$response[1]")
        if test (count $reply) = 4; and string match -qr '^[0-9]+$' -- "$reply[3]"
            if __blueberry_matches "$reply[1]" "$reply[2]"
                commandline -r -- "$reply[4]"
                commandline -C "$reply[3]"
                set redraw 1
            end
        end
    end
    if test @AUTO@ = 1
        set -l after (commandline -C; commandline -b)
        if set -q after[2]; and not set -q after[3]
            set -g __blueberry_skip "$after[2]"
            set -g __blueberry_point "$after[1]"
        else
            set -g __blueberry_point -1
        end
    end
    # The alternate screen has already restored an unchanged command line.
    # Running a VCS prompt here can consume the next Ctrl+C after Esc/F6.
    if test $redraw = 1
        commandline -f repaint
    end
end
function __blueberry_bind
    # Fish resolves shortcuts in the active map. A key in vi normal mode
    # and the same key in insert mode can have different owners.
    set -l modes default
    if string match -q '*vi*' -- "$fish_key_bindings"
        set -a modes insert
    end
    set -l mode
    for mode in $modes
        if bind -M "$mode" "$argv[1]" >/dev/null 2>&1
            printf 'Blueberry: key already bound in %s. Change [unix] in config.toml.\n' "$mode" >&2
        else
            bind -M "$mode" "$argv[1]" "__blueberry_edit $argv[2]"
        end
    end
end

set -g __blueberry_sequence 0
function __blueberry_exchange
    # Use the same numbered packets as the Readline adapter. A cancelled
    # read can leave an old edit in the FIFO, even if the next line has
    # exactly the same text and cursor. Do not apply that reply.
    set -g __blueberry_sequence (builtin math "$__blueberry_sequence + 1"); or return
    set -l id "$__blueberry_sequence"
    printf '\0readline\t%s\t%s\0' "$id" "$argv[1]" >"$__blueberry_in"; or return
    # With a directly redirected FIFO, Fish 4 can read past the first
    # NUL and discard the next packet. Use -n with the reader's frame
    # limit to stop at the first NUL, even with multiple replies queued.
    while read -lz -n 131072 -d \t got reply <"$__blueberry_out"
        if test "$got" = "$id"
            printf '%s' "$reply"
            return 0
        end
    end
    return 1
end

# All drawing is confined to the active command line. A prompt hook runs
# after Fish's own editing functions, including Unicode insertion and undo.
function __blueberry_clear
    if test @AUTO@ = 1; and test -p "$__blueberry_in"
        __blueberry_exchange close >/dev/null
    end
end

# Fish 3.6/3.7's repaint callback sees the previous commandline snapshot.
# The native abbreviation check flushes it but is safe for per-key use only
# with an empty abbreviation table. Check again after every command. Never
# expand a user's abbreviation until the user's own binding would do so.
function __blueberry_refresh_bindings
    if not set -q __blueberry_refresh_mode
        return
    end
    set -l names (abbr --list)
    if set -q names[1]
        if not set -q __blueberry_conflict
            printf 'Blueberry: Fish %s with abbreviations needs manual completion. Use the configured manual menu key or Fish 4.\n' "$version" >&2
        end
        set -g __blueberry_conflict 1
        set -l i 0
        for key in $__blueberry_refresh_keys
            set i (math $i + 1)
            set -l current (bind --user -M "$__blueberry_refresh_mode" "$key" 2>/dev/null | string collect)
            if test "$current" = "$__blueberry_refresh_maps[$i]"
                bind --erase --user -M "$__blueberry_refresh_mode" "$key"
            end
        end
        set -e __blueberry_refresh_mode
    end
end

function __blueberry_live_names
    set -l funcs (functions --names | string match -r '^[[:alnum:]_+.@:-]+$' | string join ' ')
    set -l builtins (builtin -n | string join ' ')
    set -l names (set --names --export | string join ' ')
    string join \t -- '' "$funcs" "$builtins" "$names"
end

function __blueberry_sync --on-event fish_prompt
    # Fish 3.3 also emits fish_prompt for a nested read, including read -s.
    # Never arm that editor. Check before touching its command line.
    set -g __blueberry_in ''
    set -q __blueberry_running; and return
    test (status current-command) = fish; or return
    set -g __blueberry_in "$__blueberry_request"
    test @AUTO@ = 1; or return
    if set -q __blueberry_vi_insert
        # Fish 4 checks user catch-alls before its preset Escape. Keep a
        # plain self-insert in the preset map, behind native vi shortcuts.
        set -l preset (bind --preset -M insert '' 2>/dev/null | string collect)
        if test "$preset" = "bind --preset -M insert '' self-insert"; and not bind --user -M insert '' >/dev/null 2>&1
            bind --preset -M insert '' $__blueberry_vi_insert
        else
            printf 'Blueberry: custom insert binding preserved. Use the manual menu or change [unix] in config.toml.\n' >&2
        end
        set -e __blueberry_vi_insert
    end
    if set -q __blueberry_rearm; and not set -q __blueberry_conflict
        # A command can add a read-only widget without replacing either
        # insert key. In that case the last edit must repaint even if more
        # input is waiting. Only compare Fish's own descriptions as data.
        for mapping in (bind --user -M default)
            if not contains -- "$mapping" $__blueberry_known_maps
                functions -e __blueberry_batch
                set -e __blueberry_pending
                set -e __blueberry_batch_maps
                set -e __blueberry_known_maps
                break
            end
        end
        for key in $__blueberry_rearm
            # Commands may have installed a user's own binding since preexec.
            if contains -- "$fish_key_bindings" '' fish_default_key_bindings; and not bind --user -M default "$key" >/dev/null 2>&1
                if set -q __blueberry_pending
                    __blueberry_bind_batch "$key"
                else if test -z "$key"
                    __blueberry_map default '' self-insert $__blueberry_flush repaint-mode
                else
                    __blueberry_map default ' ' self-insert expand-abbr repaint-mode
                end
            end
        end
        set -e __blueberry_rearm
    end
    set -g __blueberry_point -1
    __blueberry_refresh_bindings
    test -p "$__blueberry_in"; or return
    set -l values
    for key in @SESSION_KEYS@
        set -l value (string join : -- $$key | string collect)
        if test (count $value) -gt 1; or string match -qr '[[:cntrl:]]' -- "$value"
            set value ''
        end
        set -a values "$value"
    end
    set -l env (string join \t -- $values)
    if test "$env" != "$__blueberry_env"
        set -g __blueberry_env "$env"
        printf 'env\t%s\0' "$env" >"$__blueberry_in"
    end
    set -l packet (__blueberry_live_names)
    if test "$packet" != "$__blueberry_names"
        set -g __blueberry_names "$packet"
        printf 'shell\t%s\0' "$packet" >"$__blueberry_in"
    end
end

function __blueberry_stop --on-event fish_preexec --on-event fish_exit
    set -g __blueberry_running 1
    # A nested read can suppress variable handlers. It must start in
    # Fish's own mode and cannot see the transient mode or our probe.
    if set -q __blueberry_batch_maps
        set -l i 0
        for key in $__blueberry_batch_keys
            set i (math $i + 1)
            set -l current (bind --user -M default "$key" 2>/dev/null | string collect)
            if test "$current" = "$__blueberry_batch_maps[$i]"
                bind --erase --user -M default "$key"
                set -ga __blueberry_rearm "$key"
            end
        end
    end
    set -e __blueberry_previous
    set -e __blueberry_skip
    set -e __blueberry_reflow
    __blueberry_clear
    set -g __blueberry_in ''
end

function __blueberry_resume --on-event fish_postexec
    set -e __blueberry_running
end

function __blueberry_cancel --on-event fish_cancel
    if set -q __blueberry_pending; and test "$fish_bind_mode" = __blueberry_batch
        set -g fish_bind_mode default
    end
    set -e __blueberry_previous
    set -e __blueberry_skip
    set -e __blueberry_reflow
    # A signal can interrupt read -z before it drains a reply, leaving a
    # control packet for the next edit. Cancellation needs no acknowledgement.
    if test @AUTO@ = 1; and test -p "$__blueberry_in"
        # Terminate an interrupted snapshot before cancelling its preview.
        printf '\0clear\0' >"$__blueberry_in"
    end
    set -g __blueberry_point -1
end

function __blueberry_dispatch
    __blueberry_action $argv
end

function __blueberry_action
    if test -p "$__blueberry_in"
        set -l current (commandline -C; commandline -b)
        # An action without a snapshot retires a stale overlay and delegates
        # to Fish. Never offer just the first line for acceptance.
        set -l request "$argv[1]"
        if set -q current[2]; and not set -q current[3]
            set request "$request"\t"$current[1]"\t"$PWD"\t"$current[2]"
        end
        set -l reply (__blueberry_exchange "$request"); or return
        if test "$reply" = handled
            set -g __blueberry_skip "$current[2]"
            set -g __blueberry_point "$current[1]"
            return
        end
        set -l fields (string split \t -- "$reply")
        if test (count $fields) = 3; and test "$fields[1]" = edit; and string match -qr '^[0-9]+$' -- "$fields[2]"
            if __blueberry_matches "$current[1]" "$current[2]"
                set -g __blueberry_previous "$current[1]" "$current[2]" "$fields[2]" "$fields[3]"
                commandline -r -- "$fields[3]"
                commandline -C "$fields[2]"
                set -g __blueberry_skip "$fields[3]"
                set -g __blueberry_point "$fields[2]"
                if set -q __blueberry_resized
                    # The previous overlay can wrap onto another physical row
                    # during a resize. Recompute Fish's prompt and soft wraps.
                    set -e __blueberry_resized
                    commandline -f repaint
                end
            end
            return
        end
    end
    if functions -q "$argv[2]"
        "$argv[2]"
    else
        commandline -f "$argv[2]"
    end
end

# In Fish 3 an external commandline replacement can reset native undo.
# Retain just one inverse edit for the unchanged, freshly inserted result.
function __blueberry_undo
    if test -n "$__blueberry_in"; and set -q __blueberry_previous[4]
        and test "$__blueberry_point" = "$__blueberry_previous[3]"
        and __blueberry_matches "$__blueberry_previous[3]" "$__blueberry_previous[4]"
        commandline -r -- "$__blueberry_previous[2]"
        commandline -C "$__blueberry_previous[1]"
        set -e __blueberry_previous
        set -g __blueberry_point -1
        commandline -f repaint
    else
        set -e __blueberry_previous
        commandline -f undo repaint-mode
    end
end

function __blueberry_bind_batch
    if test -z "$argv[1]"
        bind -M default -m __blueberry_batch '' self-insert
    else
        bind -M default -m __blueberry_batch ' ' self-insert expand-abbr
    end
end

function __blueberry_map
    if not bind --user -M "$argv[1]" "$argv[2]" >/dev/null 2>&1
        if set -q __blueberry_pending; and contains -- "$argv[2]" '' ' '
            __blueberry_bind_batch "$argv[2]"
            set -ga __blueberry_batch_keys "$argv[2]"
            set -ga __blueberry_batch_maps (bind --user -M default "$argv[2]" | string collect)
        else
            bind -M "$argv[1]" "$argv[2]" $argv[3..]
        end
        if set -q __blueberry_refresh_mode
            set -ga __blueberry_refresh_keys "$argv[2]"
            set -ga __blueberry_refresh_maps (bind --user -M "$argv[1]" "$argv[2]" | string collect)
        end
    else
        printf 'Blueberry: custom key preserved in %s. Use the manual menu or change [unix] in config.toml.\n' "$argv[1]" >&2
    end
end

# The active path is empty outside the main prompt, including during a
# masked read. Manual bindings only need an active editor. A writer also
# needs a live FIFO, so one -p check covers both conditions on each insert.
set -g __blueberry_in ''
set -g __blueberry_request (string replace -r 'editor\.sock$' overlay.in -- "$BLUEBERRY_EDITOR_SOCKET")
set -g __blueberry_out (string replace -r 'editor\.sock$' overlay.out -- "$BLUEBERRY_EDITOR_SOCKET")
if test @AUTO@ = 1; and test -p "$__blueberry_request"
    function __blueberry_update
        if set -q __blueberry_vi; and test "$fish_bind_mode" != insert
            # No menu survives leaving insert mode. A pending resize
            # must not consume the first edit after returning to it.
            set -e __blueberry_reflow
            return
        end
        if test -p "$__blueberry_in"; and not set -q __blueberry_conflict
            set -l line (commandline -b)
            set -l point (commandline -C)
            if set -q __blueberry_reflow
                set -e __blueberry_reflow
                if not set -q line[2]
                    printf 'resize\t%s\t%s\t%s\t%s\t%s\t%s\0' $fish_pid $COLUMNS $LINES "$point" "$PWD" "$line" >"$__blueberry_in"
                end
            else if set -q line[2]
                printf 'clear\0' >"$__blueberry_in"
            else if set -q __blueberry_geometry; or test "$__blueberry_point" != "$point"; or test "$__blueberry_skip" != "$line"
                set -g __blueberry_point -1
                printf 'auto\t%s\t%s\t%s\t%s\t%s\t%s\0' $fish_pid $COLUMNS $LINES "$point" "$PWD" "$line" >"$__blueberry_in"
            end
        end
    end
    set -l mode default
    if string match -q '*vi*' -- "$fish_key_bindings"
        set mode insert
        set -g __blueberry_vi 1
        # Native Escape and vi commands still own mode transitions.
        function __blueberry_leave_insert --on-variable fish_bind_mode
            if test "$fish_bind_mode" != insert; and test -p "$__blueberry_in"
                printf '\0clear\0' >"$__blueberry_in"
                set -g __blueberry_point -1
            end
        end
    end
    set -l flush
    if string match -qr '^3\.[67]\.' -- "$version"
        set -g __blueberry_refresh_mode "$mode"
        set flush expand-abbr
        __blueberry_refresh_bindings
    end
    # Keep interrupt processing inside Fish. A signal-driven snapshot can
    # swallow a simultaneous Ctrl+C, leaving the command in the buffer.
    function __blueberry_resize --on-variable COLUMNS --on-variable LINES
        test -p "$__blueberry_in"; or return
        set -q __blueberry_conflict; and return
        set -g __blueberry_resized 1
        # Older Fish can run this handler before both dimensions have
        # changed. Queue one mode repaint so the editor finishes reflowing
        # the input before we reformat the selected row.
        set -q __blueberry_reflow; and return
        set -g __blueberry_reflow 1
        if set -q __blueberry_reset
            commandline -f repaint-mode
        else
            __blueberry_update
        end
    end
    set -l update __blueberry_update
    # Fish 4.0.2 loops on a catch-all binding that combines self-insert
    # with a script. Keep input inside Fish and observe its mode repaint,
    # as on Fish 3. Newer versions can run the update in the binding.
    if string match -qr '^(3\.|4\.0\.)' -- "$version"
        set update repaint-mode
    end
    # Fish can merge a run of native self-insert events into one undo
    # group. Queue a mode repaint only at the end of such a burst. Preserve
    # vi/custom modes and avoid changing mode under existing observers.
    # A user's next key may only inspect the editor, with no later edit
    # to publish the final character. Check before installing our own keys.
    if test "$update" = repaint-mode; and test "$mode" = default; and contains -- "$fish_key_bindings" '' fish_default_key_bindings
        set -l gate (string replace -r 'editor\.sock$' overlay.pending -- "$BLUEBERRY_EDITOR_SOCKET")
        if test -p "$gate"; and not bind --user -M default | string match -q '*'
            and not functions --handlers 2>/dev/null | string match -q '*fish_bind_mode*'
            set -g __blueberry_pending "$gate"
            set -g __blueberry_flush $flush
            if string match -q '4.*' -- "$version"
                set -g -- __blueberry_silent --no-event
            end
            function __blueberry_batch --on-variable fish_bind_mode
                switch "$fish_bind_mode"
                    case __blueberry_batch
                        set -g $__blueberry_silent fish_bind_mode default
                        test -p "$__blueberry_in"; or return
                        test -p "$__blueberry_pending"; or return
                        printf 'pending\0' >"$__blueberry_in"; or return
                        read -ln1 more <"$__blueberry_pending"; or return
                        switch "$more"
                            case 0
                                commandline -f $__blueberry_flush repaint-mode
                        end
                end
            end
        end
    end
    if test "$update" = repaint-mode
        if functions -q fish_mode_prompt
            functions -c fish_mode_prompt __blueberry_mode
        end
        # Fish 3.3–3.6 can emit CR without restoring the edit column when
        # repaint-mode sees an unchanged mode prompt. Alternate two SGR
        # resets with identical appearance, so Fish paints the new cursor
        # from its cached prompt without running the user's prompt again.
        set -g __blueberry_reset \e\[0m \e\[m
        function fish_mode_prompt
            if functions -q __blueberry_mode
                __blueberry_mode
            end
            printf '%s' "$__blueberry_reset[1]"
            set -g __blueberry_reset $__blueberry_reset[2..1]
            __blueberry_update
        end
    end
    if not set -q __blueberry_conflict
        set -l insert $update
        if test "$update" = __blueberry_update; and test "$mode" = default
            and contains -- "$fish_key_bindings" '' fish_default_key_bindings
            and not bind --user -M default '' >/dev/null 2>&1
            # Fish 4.1+ sees the edit after native self-insert. Keep the
            # binding literal, so PWD, the active FIFO and editor state are
            # read at dispatch, never interpolated into executable code.
            # Only the geometry is shared across insertions. Fish can
            # change the height without changing the width.
            function __blueberry_measure --on-variable COLUMNS --on-variable LINES
                set -g __blueberry_geometry fish\t$fish_pid\t$COLUMNS\t$LINES
            end
            __blueberry_measure
            # Fish parses the binding on every key. Keep the guard and
            # redirection in the already parsed function. A nested reader
            # must never open the FIFO, even for an empty edit.
            function __blueberry_send
                test -p "$__blueberry_in"; or return
                begin
                    commandline -C
                    and commandline
                    string join0 -- "$__blueberry_geometry"\t"$PWD"
                end >"$__blueberry_in"
            end
            set insert __blueberry_send
            # The automatic list already offers completions. Keep an
            # explicit preference and leave the parent Fish unchanged.
            if not set -q fish_autosuggestion_enabled
                set -g fish_autosuggestion_enabled 0
            end
        end
        if test "$mode" = insert; and string match -q '4.*' -- "$version"
            # The first prompt can reset preset bindings after config.fish.
            set -g __blueberry_vi_insert self-insert $flush $insert
        else
            __blueberry_map $mode '' self-insert $flush $insert
        end
        __blueberry_map $mode ' ' self-insert expand-abbr $insert
        if test "$update" = __blueberry_update
            # Fish 4 lets the binding observe the completed native delete.
            # Running a second prompt here can consume a pending Ctrl+C.
            __blueberry_map $mode \x7f backward-delete-char __blueberry_update
        else if string match -q '3.*' -- "$version"
            # The alternating mode reset also restores the cursor across a
            # soft wrap on 3.3. A full prompt here can give the next Ctrl+C
            # to a VCS job instead of clearing the editor.
            __blueberry_map $mode \x7f backward-delete-char $flush repaint-mode
        else
            __blueberry_map $mode \x7f backward-delete-char $flush repaint
        end
        __blueberry_map $mode \cu backward-kill-line $flush $update
        __blueberry_map $mode \e\[D backward-char $flush $update
        __blueberry_map $mode \e\[C forward-char $flush $update
        if string match -q '3.3.*' -- "$version"
            __blueberry_map $mode \eOD backward-char $flush repaint-mode
            __blueberry_map $mode \eOC forward-char $flush repaint-mode
        end
        if string match -q '3.*' -- "$version"
            __blueberry_map $mode \x1f __blueberry_undo
        else
            __blueberry_map $mode \x1f undo $update
        end
        __blueberry_map $mode \t '__blueberry_dispatch take complete'
        __blueberry_map $mode \e\[A '__blueberry_dispatch prev up-or-search'
        __blueberry_map $mode \e\[B '__blueberry_dispatch next down-or-search'
        if test $mode = default
            __blueberry_map $mode \e '__blueberry_dispatch cancel cancel'
        end
    end
end

__blueberry_bind \e\[@TRIGGER@~ menu
__blueberry_bind \e\[@HUB@~ hub
functions -e __blueberry_bind
if set -q __blueberry_pending
    set -g __blueberry_known_maps (bind --user -M default)
end

if string match -q '*/blueberry-next' -- "$BLUEBERRY_BIN"; and not type -q blueberry-next
    function blueberry-next
        "$BLUEBERRY_BIN" $argv
    end
end
