#!/usr/bin/env bash
# CI exercises installed shells in their native completion contexts.
set -euo pipefail
export BLUEBERRY_BIN="$PWD/${1#./}" BLUEBERRY_NO_HISTORY=1
export HOME="$(mktemp -d)" XDG_CONFIG_HOME
XDG_CONFIG_HOME="$HOME/.config"
cd "$HOME"
for name in bash zsh fish pwsh; do
    "$BLUEBERRY_BIN" init --shell "$name" > "init.$name"
done
bash --noprofile --norc -c 'source init.bash; COMP_LINE="git log --one"; COMP_POINT=13; _blueberry_complete; printf "%s\n" "${COMPREPLY[@]}"' | grep -x -- "--oneline"
zsh -f -c 'source init.zsh; function compadd { print -l -- "$@" }; LBUFFER="git log --one"; _blueberry_complete' | grep -x -- "--oneline"
fish --no-config -c "source init.fish; complete -C 'git log --one'" | grep -x -- "--oneline"
pwsh -NoProfile -NonInteractive -Command '
  $ErrorActionPreference="Stop"
  . ([scriptblock]::Create((Get-Content ./init.pwsh -Raw)))
  if ("--oneline" -notin (TabExpansion2 "git log --one" 13).CompletionMatches.CompletionText) {throw "missing native option"}
'
