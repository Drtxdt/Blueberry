# Run in a fresh Desktop process. Indirect launchers (including Python)
# can pass the Core module directory through to 5.1 ahead of its own.
param(
    [Parameter(Mandatory=$true)][string]$Installer,
    [Parameter(Mandatory=$true)][string]$PackagePath,
    [Parameter(Mandatory=$true)][string]$InstallRoot,
    [Parameter(Mandatory=$true)][string]$ConfigRoot,
    [Parameter(Mandatory=$true)][string]$CoreModules,
    [switch]$BadChecksum
)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -ne 5) { throw 'Expected Windows PowerShell 5.1' }
$expectedPath = "$CoreModules;$PSHOME\Modules"
$env:PSModulePath = $expectedPath
try {
    & $Installer -PackagePath $PackagePath -InstallRoot $InstallRoot -ConfigRoot $ConfigRoot -NoPrompt -NoPath
    if (-not $?) { throw 'Legacy bootstrap failed' }
    if ($BadChecksum) { throw 'Corrupt package was accepted' }
}
catch {
    if (-not $BadChecksum -or $_.Exception.Message -cne 'Package SHA-256 verification failed.') { throw }
}
if ($env:PSModulePath -cne $expectedPath) { throw 'Bootstrap changed the caller module path' }
