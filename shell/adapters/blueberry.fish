function __blueberry_complete
    set -l bin blueberry
    if set -q BLUEBERRY_BIN
        set bin $BLUEBERRY_BIN
    end
    commandline --cut-at-cursor --current-process | "$bin" complete --shell fish --stdin --words
end
for tool in @ROOTS@
    complete -c $tool -k -a '(__blueberry_complete)'
end
