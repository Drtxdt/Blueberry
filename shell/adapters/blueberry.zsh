# Load after compinit; -D avoids writing a completion dump if none is loaded.
if (( ! $+functions[compdef] )); then
    autoload -Uz compinit
    compinit -D -i
fi
_blueberry_complete() {
    local -a matches
    local result
    result=$(print -rn -- "$LBUFFER" | "${BLUEBERRY_BIN:-blueberry}" complete --shell zsh --stdin --words)
    matches=("${(@f)result}")
    if [[ -n $result ]]; then
        compadd -Q -V blueberry -- "${matches[@]}"
    else
        _default
    fi
}
compdef _blueberry_complete @ROOTS@
