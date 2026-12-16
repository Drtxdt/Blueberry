#!/usr/bin/env bash
# All three tools are Ubuntu packages. Unrelated preconfigured vendor feeds
# can be inaccessible from individual runners. Keep Ubuntu signature checks
# and scope the source selection to these invocations.
set -euo pipefail
sources=/etc/apt/sources.list.d/ubuntu.sources
if [[ ! -s $sources ]]; then
    sources=/etc/apt/sources.list
fi
options=(-o "Dir::Etc::sourcelist=$sources" -o Dir::Etc::sourceparts=- -o Acquire::Retries=3)
sudo apt-get "${options[@]}" update -qq
sudo apt-get "${options[@]}" install -y fish zsh tmux
