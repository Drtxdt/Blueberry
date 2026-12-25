"""Linux PowerShell fixture for the offline, paired holdout observer."""
from pathlib import Path
import json
import shutil
import subprocess
import tempfile

# PowerShell Gallery's PSCompletions 8.0.6. Check all PowerShell entry
# points in addition to the two binaries checked by compare-typing.
ADAPTER = {
    "psd1": "702ea6920bae2aea2afa6c5fc5b94cc124c29fdbd5b5672a0b3e996a312a90d2",
    "psm1": "116a416038b57e694829bb9026f05fe04a617a20a9d3ee16d9584918bf9f864f",
    "ps1": "810c0434393a44d225f02ab2a2906f5e276ed983743dca4bc2111e3a2971be4c",
}

# This file is sourced once before the first edit. No task text, package
# mapping or other plan input may appear in the script. Leave Tab and the
# completion engine alone. Only the peer's alternate-screen picker gets CR.
PROFILE = r"""
$ErrorActionPreference = 'Stop'
Set-PSReadLineOption -HistorySaveStyle SaveNothing -PredictionSource None
Set-PSReadLineKeyHandler -Chord Ctrl+b -Function BackwardChar
function global:prompt {
    [Console]::Write("$([char]27)[2J$([char]27)[H")
    'BB> '
}
Set-PSReadLineKeyHandler -Chord F10 -ScriptBlock {
    $s = ''
    $p = 0
    [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$s, [ref]$p)
    [Console]::Write("$([char]29)$s$([char]30)")
    [Microsoft.PowerShell.PSConsoleReadLine]::RevertLine()
}
"""

# Use the same trusted Jammy environment as the three Unix shells. Import
# only the enumerated tool paths, never shell functions or commands.
HUMBLE = r"""
$pairs = & /bin/bash --noprofile --norc -c 'source /opt/ros/humble/setup.bash && source /candidate/miniconda3/etc/profile.d/conda.sh && conda activate base && env -0'
if ($LASTEXITCODE) { throw 'Environment unavailable' }
foreach ($entry in ($pairs -split [char]0)) {
    $k, $v = $entry -split '=', 2
    if ($k -cmatch '^(PATH|PYTHONPATH|AMENT_PREFIX_PATH|COLCON_PREFIX_PATH|CMAKE_PREFIX_PATH|LD_LIBRARY_PATH|PKG_CONFIG_PATH|ROS_[A-Z_]+|CONDA_[A-Z_]+)$') {
        [Environment]::SetEnvironmentVariable($k, $v)
    }
}
if ($env:CONDA_PREFIX -cne '/candidate/miniconda3' -or $env:ROS_DISTRO -cne 'humble') { throw 'Wrong tool roots' }
python -m pip --version >$null
if ($LASTEXITCODE) { throw 'pip unavailable' }
ros2 --help >$null 2>"$HOME/.ros-cli-errors"
if ($LASTEXITCODE -or (Get-Item -Force -LiteralPath "$HOME/.ros-cli-errors").Length) { throw 'ROS plugin error' }
"""

HUMBLE_PY310 = HUMBLE + r"""
$env:VIRTUAL_ENV = '/candidate/venv'
$env:PATH = "$env:VIRTUAL_ENV/bin:$env:PATH"
if ((Get-Command python3).Source -cne '/candidate/venv/bin/python3' -or
    (Get-Command pip3).Source -cne '/candidate/venv/bin/pip3') { throw 'Wrong Python or pip' }
pip3 --version >$null
if ($LASTEXITCODE) { throw 'pip3 unavailable' }
"""

IMPORT = r"""
$env:PSCOMPLETIONS_DATA_DIR = "$HOME/psc/data"
# ScriptsToProcess also registers a version-0.0 .ps1 under the same name.
$loaded = @(Import-Module "$HOME/psc/PSCompletions.psd1" -ErrorAction Stop -PassThru |
    Where-Object { $_.Path -ceq "$HOME/psc/PSCompletions.psm1" })
if ($loaded.Count -ne 1 -or $loaded[0].Version.ToString() -ne '8.0.6' -or
    $PSCompletions.version -ne '8.0.6') { throw 'Wrong module' }
"""

PEER = r"""
# If the picker disappears, an unexpected Enter must never submit a task.
# The only command allowed here is the terminal harness's fixed teardown.
Set-PSReadLineKeyHandler -Chord Enter -ScriptBlock {
    $s = ''
    $p = 0
    [Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$s, [ref]$p)
    if ($s -ceq 'exit 0') {
        [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
    } else {
        [Console]::Write("$([char]27)]9009;rejected$([char]7)")
    }
}
"""

READY = r"""
[Console]::Write('BB' + 'ARMED')
"""
REJECTED = b"\x1b]9009;rejected\x07"


def install(root, other, setup, language, mode, trial):
    private = root / "psc"
    ignore = ["temp", "home"]
    if setup == "fresh":
        ignore.append("data")
    shutil.copytree(other, private, ignore=shutil.ignore_patterns(*ignore))
    if setup == "fresh":
        # Let the unmodified module seed its offline data and defaults.
        # A separate measured shell still performs its own lazy initialization.
        env = dict(HOME=str(root), PATH="/usr/bin:/bin", LANG="C.UTF-8",
                   POWERSHELL_UPDATECHECK="Off", POWERSHELL_TELEMETRY_OPTOUT="1")
        init = "$ErrorActionPreference = 'Stop'\nImport-Module PSReadLine\n" + IMPORT
        subprocess.run([shutil.which("pwsh"), "-NoProfile", "-NonInteractive", "-Command",
                        init + "$PSCompletions.initialize()"], cwd=root, env=env, check=True, timeout=30)
        trial["require_fresh"](private)
    settings = private / "data/settings.json"
    data = json.loads(settings.read_bytes())
    data["config"]["language"] = language
    key = {"psc-tab": "Tab", "psc-f6": "F6"}[mode]
    if mode == "psc-f6":
        data["config"]["trigger_key"] = key
    settings.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
    return IMPORT + PEER + (
        "if ((Get-PSReadLineKeyHandler -Chord " + key + ").Function -ne "
        "'PSCompletionsMenuComplete') { throw 'Unbound completion key' }\n"
    )


def session(args, mode, lang, tasks, *, observe, prepare, rows=None, trial, initialize=b""):
    peer = mode in ("psc-tab", "psc-f6")
    if not peer and mode not in ("auto", "manual"):
        raise ValueError("Unsupported PowerShell peer")
    if rows is None:
        rows = []
    with tempfile.TemporaryDirectory(prefix="bb-pwsh-") as home:
        root = Path(home)
        prepare(root)
        if initialize not in (b"", HUMBLE.encode(), HUMBLE_PY310.encode()):
            raise ValueError("Unsupported PowerShell fixture")
        profile = PROFILE + initialize.decode()
        if peer:
            profile += install(root, args.psc, args.setup, lang, mode, trial)
        (root / "observer.ps1").write_text(profile + READY, encoding="utf-8")
        name = "pwsh-auto" if mode == "auto" else "pwsh"
        term = trial["bench"]["Terminal"](args.exe, name, root, root / "cache",
                                         enhanced=not peer, language=lang)
        try:
            term.cancel()
            term.write(b". ./observer.ps1\r")
            term.read(b"BBARMED", 15)
            term.read(b"\0", .2, partial=True)
            for task in tasks:
                rows.append(observe(term, mode, task))
            if peer and args.setup == "fresh":
                trial["require_fresh"](root / "psc")
        finally:
            term.close()
    return rows
