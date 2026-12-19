# Replace only the executable of an existing, isolated Next installation.
# Roll back by supplying a previous backup as Source and swapping the two hashes.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Source,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$SourceSHA256,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$InstalledSHA256,
    [string]$Destination = (Join-Path $env:LOCALAPPDATA 'Blueberry-Next')
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Get-NextHash([string]$Path) {
    $hash = [Security.Cryptography.SHA256]::Create()
    try {
        $stream = [IO.File]::OpenRead($Path)
        try { [BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '') }
        finally { $stream.Dispose() }
    } finally { $hash.Dispose() }
}
function Assert-NextItem([string]$Path, [bool]$Directory) {
    $item = Get-Item -LiteralPath $Path -Force
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.PSIsContainer -ne $Directory) {
        throw "Expected an ordinary Next installation at $Path"
    }
}

$root = [IO.Path]::GetFullPath($Destination)
$exe = Join-Path $root 'blueberry-next.exe'
$sourcePath = (Resolve-Path -LiteralPath $Source).ProviderPath
$config = Join-Path $root 'config\config.toml'
Assert-NextItem $root $true
Assert-NextItem (Join-Path $root 'config') $true
Assert-NextItem (Join-Path $root 'cache') $true
foreach ($path in @($sourcePath, $exe, $config, (Join-Path $root 'Blueberry-Next.cmd'))) {
    Assert-NextItem $path $false
}
$mutex = [IO.FileStream]::new((Join-Path $root '.next-update.lock'), [IO.FileMode]::CreateNew,
    [IO.FileAccess]::ReadWrite, [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
try {
    if ((Get-NextHash $sourcePath) -ne $SourceSHA256) { throw 'Source SHA-256 mismatch' }
    if ((Get-NextHash $exe) -ne $InstalledSHA256) { throw 'Installed Next changed' }
    if ($InstalledSHA256 -eq $SourceSHA256) {
        return [pscustomobject]@{Executable=$exe; SHA256=$SourceSHA256; Backup=$null}
    }
    $old = $InstalledSHA256.Substring(0, 7).ToLowerInvariant()
    $backup = Join-Path $root "previous-$old.exe.bak"
    $nonce = [Guid]::NewGuid().ToString('N')
    if (Test-Path -LiteralPath $backup) { $backup = Join-Path $root "previous-$old-$nonce.exe.bak" }
    $stage = Join-Path $root ".next-$nonce"
    $null = New-Item -ItemType Directory -Path $stage
    $temp = Join-Path $stage 'blueberry-next.exe'
    try {
        [IO.File]::Copy($sourcePath, $temp, $false)
        if ((Get-NextHash $temp) -ne $SourceSHA256) { throw 'Staging verification failed' }
        & $temp --config $config config check | Out-Host
        if ($LASTEXITCODE -ne 0) { throw 'The current configuration failed validation' }
        if ((Get-NextHash $exe) -ne $InstalledSHA256) { throw 'Next changed during verification' }
        [IO.File]::Replace($temp, $exe, $backup)
        if ((Get-NextHash $exe) -ne $SourceSHA256 -or (Get-NextHash $backup) -ne $InstalledSHA256) {
            throw "Replacement verification failed. Inspect the backup at $backup"
        }
        [pscustomobject]@{Executable=$exe; SHA256=$SourceSHA256; Backup=$backup}
    } finally {
        if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
        if (-not [IO.Directory]::GetFileSystemEntries($stage).Length) { [IO.Directory]::Delete($stage) }
    }
} finally { $mutex.Dispose() }
