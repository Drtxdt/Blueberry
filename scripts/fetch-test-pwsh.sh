#!/usr/bin/env bash
# Keep the PowerShell host out of the candidate. Install in runner scratch space.
set -euo pipefail
dest=${1:?expected an unused directory}
mkdir -m 755 -- "$dest"
curl --fail --location --retry 3 --proto '=https' --proto-redir '=https' \
    -o "$dest.tar.gz" https://github.com/PowerShell/PowerShell/releases/download/v7.6.6/powershell-7.6.6-linux-x64.tar.gz
echo "ddbc4a2d113bbd46d283cfedcbcd117a70caefd7673f41f2b4e0000badf103bc  $dest.tar.gz" | sha256sum -c
tar -xzf "$dest.tar.gz" -C "$dest"
chmod 755 "$dest" "$dest/pwsh"
