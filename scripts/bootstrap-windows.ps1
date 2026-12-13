#requires -Version 7.0
<#
.SYNOPSIS
  Prepare the pinned private PSReadLine editors and ConPTY for Windows x64.
  All generated dependencies live below target. No system install, no profile edits.
#>
[CmdletBinding()]
param([string]$Dotnet)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $IsWindows -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    throw 'This bootstrap is for Windows x64 only.'
}
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$target = Join-Path $root 'target'
[IO.Directory]::CreateDirectory($target) | Out-Null

function Get-BlueberryPinnedFile {
    param([string]$Url, [string]$Path, [string]$Hash, [string]$Algorithm = 'SHA256')
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Path)) | Out-Null
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        $part = "$Path.$([guid]::NewGuid()).part"
        try {
            curl.exe -fLsS --retry 3 --max-time 300 --proto '=https' --proto-redir '=https' -o $part $Url
            if ($LASTEXITCODE -ne 0) { throw "Download failed for $Url" }
            if ((Get-FileHash -LiteralPath $part -Algorithm $Algorithm).Hash -ne $Hash) {
                throw "Digest mismatch for $Url"
            }
            [IO.File]::Move($part, $Path)
        } finally {
            if (Test-Path -LiteralPath $part -PathType Leaf) { Remove-Item -LiteralPath $part }
        }
    }
    if ((Get-FileHash -LiteralPath $Path -Algorithm $Algorithm).Hash -ne $Hash) {
        throw "Digest mismatch in $Path"
    }
}

if (-not $Dotnet) {
    $sdk = Join-Path $target 'tools/dotnet-8.0.425'
    $Dotnet = Join-Path $sdk 'dotnet.exe'
    if (-not (Test-Path -LiteralPath $Dotnet -PathType Leaf)) {
        $archive = Join-Path $target 'tools/dotnet-sdk-8.0.425-win-x64.zip'
        Get-BlueberryPinnedFile 'https://builds.dotnet.microsoft.com/dotnet/Sdk/8.0.425/dotnet-sdk-8.0.425-win-x64.zip' $archive 'f0b6f15bf6f1a0507205c0cb102ab99e1dee875c4682c8ed94665be1d580186a06b21455e83b3a01a0ff7f4cd887b67420f2e2fe09ed985534a4cea488ae1af9' 'SHA512'
        [IO.Compression.ZipFile]::ExtractToDirectory($archive, $sdk, $true)
    }
}
$Dotnet = (Get-Command $Dotnet -CommandType Application -ErrorAction Stop).Source
$editor = Get-Content -LiteralPath (Join-Path $root 'vendor/psreadline/upstream.json') -Raw | ConvertFrom-Json -AsHashtable
foreach ($version in $editor.versions.Keys) {
    $info = $editor.versions[$version]
    Get-BlueberryPinnedFile "https://codeload.github.com/PowerShell/PSReadLine/zip/$($info.commit)" (Join-Path $target "psreadline-upstream/$version.zip") $info.archive_sha256
}
$conpty = Get-Content -LiteralPath (Join-Path $root 'vendor/conpty/upstream.json') -Raw | ConvertFrom-Json
Get-BlueberryPinnedFile $conpty.url (Join-Path $target "conpty/$($conpty.version)/package.nupkg") $conpty.sha256
python -B (Join-Path $PSScriptRoot 'prepare-conpty.py')
if ($LASTEXITCODE -ne 0) { throw 'ConPTY preparation failed.' }
python -B (Join-Path $PSScriptRoot 'prepare-editor.py') --dotnet $Dotnet
if ($LASTEXITCODE -ne 0) { throw 'Private editor build failed.' }
