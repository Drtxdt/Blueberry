# Source in Bash 4+. Falls back to the shell's own filename completion.
_blueberry_complete() {
    local word prefix before
    COMPREPLY=()
    before="${COMP_LINE:0:COMP_POINT}"
    # Readline usually treats '=' as a separate word boundary.
    prefix="${before##*[[:space:]]}"
    while IFS= read -r word; do
        if [[ $COMP_WORDBREAKS == *"="* && $prefix == *=* && $word == "${prefix%%=*}="* ]]; then
            word="${word#*=}"
        fi
        COMPREPLY+=("$word")
    done < <(printf '%s' "$before" | "${BLUEBERRY_BIN:-blueberry}" complete --shell bash --stdin --words)
    if (( ${#COMPREPLY[@]} )); then
        compopt -o noquote 2>/dev/null || :
        [[ ${COMPREPLY[0]} == */ || ${COMPREPLY[0]} == *= ]] && compopt -o nospace 2>/dev/null
    fi
    return 0
}
complete -o bashdefault -o default -F _blueberry_complete @ROOTS@
