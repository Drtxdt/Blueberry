#!/usr/bin/env bash
# Called without network access by every GNU installation job.
set -euo pipefail
cat /etc/os-release
getconf GNU_LIBC_VERSION
bash --version | head -n 1
zsh --version
fish --version
pwsh --version
python3 --version
if [[ -f /etc/arch-release ]]; then
    pacman -Q bash zsh fish glibc readline icu python tmux
    pacman -Qo /usr/lib/libgcc_s.so.1
else
    dpkg-query -W bash zsh fish libc6 libgcc-s1 'libreadline8*' 'libicu[0-9]*' python3 tmux
fi
python3 -B "$(dirname -- "$0")/test-linux-package.py" "${1:?expected a package directory}"
