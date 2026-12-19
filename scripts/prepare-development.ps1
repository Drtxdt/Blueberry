# Install an isolated, source-built candidate beside a managed Blueberry installation.
[CmdletBinding()]
param(
    [string]$Source = (Join-Path $PSScriptRoot '..\target\release\blueberry.exe'),
    [string]$Destination,
    [ValidateSet('Dev', 'Next')][string]$Channel = 'Dev'
)
$ErrorActionPreference = 'Stop'
function Get-BlueberryCandidateHash([string]$FilePath) {
    # A 5.1 process started by another shell can inherit its module path.
    $hash = [System.Security.Cryptography.SHA256]::Create()
    try {
        $stream = [System.IO.File]::OpenRead($FilePath)
        try { [System.BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '') }
        finally { $stream.Dispose() }
    } finally { $hash.Dispose() }
}
$name = "Blueberry-$Channel"
$fileName = $name.ToLowerInvariant() + '.exe'
if (-not $Destination) { $Destination = Join-Path $env:LOCALAPPDATA $name }
$Source = (Resolve-Path -LiteralPath $Source).Path
$Destination = [System.IO.Path]::GetFullPath($Destination)
if (Test-Path -LiteralPath $Destination) { throw "Choose an unused directory. Already exists at $Destination" }
$expected = Get-BlueberryCandidateHash $Source
$null = New-Item -ItemType Directory -Path $Destination
$config = Join-Path $Destination 'config'
$null = New-Item -ItemType Directory -Path $config
$null = New-Item -ItemType Directory -Path (Join-Path $Destination 'cache')
$exe = Join-Path $Destination $fileName
[System.IO.File]::Copy($Source, $exe, $false)
if ((Get-BlueberryCandidateHash $exe) -ne $expected) { throw 'Copy verification failed' }
$utf8 = [Text.UTF8Encoding]::new($false)
[System.IO.File]::WriteAllText((Join-Path $config 'config.toml'), @'
schema_version = 2
[quick_fix]
observe = false
[history]
record = false
[trigger]
vscode_light = false
'@, $utf8)
$entry = Join-Path $Destination "$name.cmd"
[System.IO.File]::WriteAllText($entry, "@echo off{N}setlocal{N}""%~dp0$fileName"" run --host-mode direct %*{N}exit /b %errorlevel%{N}".Replace('{N}',[Environment]::NewLine), [Text.Encoding]::ASCII)
& $exe config check
if ($LASTEXITCODE -ne 0) { throw 'Development config check failed' }
[PSCustomObject]@{Entry=$entry;Executable=$exe;SHA256=$expected;Config=$config}
