# The result is data. Never evaluate returned text as a shell command.
function __blueberry_edit
    set -l line (commandline -b | string collect)
    set -q line[1]; or set line ""
    set -l point (commandline -C)
    set -l reply (begin; printf '%s\0\0' "$line"; functions --names; end | "$BLUEBERRY_BIN" __editor "$argv[1]" "$point" | string split -m1 \t)
    if test (count $reply) = 2; and string match -qr '^[0-9]+$' -- "$reply[1]"
        set -l before (commandline -b | string collect)
        set -q before[1]; or set before ""
        if test (commandline -C) = "$point"; and test "$before" = "$line"
            commandline -r -- "$reply[2]"
            commandline -C "$reply[1]"
        end
    end
    commandline -f repaint
end
function __blueberry_bind
    if bind "$argv[1]" >/dev/null 2>&1
        printf 'Blueberry: key already bound. Change [unix] in config.toml.\n' >&2
    else
        bind "$argv[1]" "__blueberry_edit $argv[2]"
    end
end
__blueberry_bind \e\[@TRIGGER@~ menu
__blueberry_bind \e\[@HUB@~ hub
functions -e __blueberry_bind

if string match -q '*/blueberry-next' -- "$BLUEBERRY_BIN"; and not type -q blueberry-next
    function blueberry-next
        "$BLUEBERRY_BIN" $argv
    end
end
