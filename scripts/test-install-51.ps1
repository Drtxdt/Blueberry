[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$PackagePath)
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ('blueberry-install-51-' + [Guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory($root) | Out-Null
$legacy = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$installer = Join-Path $PSScriptRoot '../install.ps1'
$pathTest = Join-Path $PSScriptRoot '../tests/install-module-path.ps1'
$coreModules = Join-Path $PSHOME 'Modules'
$manager = Join-Path $PSScriptRoot 'manage-install.ps1'
$installRoot = Join-Path $root '中文 install'
$configRoot = Join-Path $root 'config'
$previousLocal = $env:LOCALAPPDATA
$previousRoaming = $env:APPDATA
$previousTemp = $env:TEMP
$previousTmp = $env:TMP
$env:LOCALAPPDATA = Join-Path $root 'local'
$env:APPDATA = Join-Path $root 'roaming'
function Assert-StandaloneCache($Editors) {
    $cache = Join-Path $env:TMP 'blueberry-runtime'
    if (-not $Editors.standalone_cache) {
        if (Test-Path -LiteralPath $cache) { throw 'Legacy package tried to prepare a standalone cache' }
        return
    }
    $files = @(Get-ChildItem -LiteralPath $cache -Recurse -Force -File)
    if ($Editors.standalone_cache.version -ne 1 -or $files.Count -ne 4) { throw 'Unexpected private editor cache layout' }
    foreach ($version in '2.0.0','2.4.5') {
        $main = @($Editors.files | Where-Object { $_.version -eq $version -and $_.path -cmatch '^Microsoft\.PowerShell\.PSReadLine2?\.dll$' })
        if ($main.Count -ne 1) { throw 'Missing packaged editor identity' }
        $entry = @($files | Where-Object { $_.Directory.Name -eq $version -and $_.Name -ceq $main[0].path })
        if ($entry.Count -ne 1) { throw 'Missing prepared editor' }
        $module = $entry[0].Directory
        if ($module.Parent.Name -cne 'PSReadLine' -or $module.Parent.Parent.Name -cnotmatch '^[0-9a-f]{64}$' -or $module.Parent.Parent.Parent.FullName -ne $cache) {
            throw 'Unexpected standalone module location'
        }
        if ((Get-FileHash -LiteralPath $entry[0].FullName).Hash -ine $main[0].sha256 -or
            (Get-FileHash -LiteralPath (Join-Path $module.FullName 'direct-bridge.dll')).Hash -ine $Editors.standalone_cache.bridge_sha256) {
            throw 'Prepared DLL does not match package manifest'
        }
    }
}
try {
    $payload = Join-Path $root 'payload'
    Expand-Archive -LiteralPath $PackagePath -DestinationPath $payload
    $release = Get-Content -LiteralPath (Join-Path $payload 'release.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $version = $release.version
    $notes = Join-Path $root 'previous-notes.md'
    [IO.File]::WriteAllText($notes, 'Previous package fixture')
    $firstOutput = Join-Path $root 'first'
    & (Join-Path $PSScriptRoot 'release.ps1') -ExePath (Join-Path $payload 'blueberry.exe') -Version $version -OutputDirectory $firstOutput -ReleaseNotesPath $notes -LicenseNoticesPath (Join-Path $payload 'THIRD-PARTY-NOTICES.txt') | Out-Null
    $firstPackage = (Get-ChildItem -LiteralPath $firstOutput -Filter '*.zip').FullName
    $env:TEMP = $env:TMP = [IO.Directory]::CreateDirectory((Join-Path $root 'tmp')).FullName
    & $legacy -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $installer -PackagePath $firstPackage -InstallRoot $installRoot -ConfigRoot $configRoot -NoPrompt -NoPath
    if ($LASTEXITCODE -ne 0) { throw '5.1 bootstrap failed' }
    Assert-StandaloneCache $release.build.private_editors
    $config = Join-Path $configRoot 'config.toml'
    [IO.File]::AppendAllText($config, "`n# preserved across upgrades`n")
    $before = (Get-FileHash -LiteralPath $config).Hash
    & $manager -Action Upgrade -PackagePath $PackagePath -InstallRoot $installRoot
    & $legacy -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $manager -Action Rollback -InstallRoot $installRoot
    if ($LASTEXITCODE -ne 0) { throw 'Cross-runtime rollback failed' }
    & $legacy -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $pathTest -Installer $installer -PackagePath $PackagePath -InstallRoot $installRoot -ConfigRoot $configRoot -CoreModules $coreModules
    if ($LASTEXITCODE -ne 0) { throw 'Repeated bootstrap failed' }
    Assert-StandaloneCache $release.build.private_editors
    if ((Get-FileHash -LiteralPath $config).Hash -ne $before) { throw 'Upgrade changed user configuration' }
    & $legacy -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $manager -Action Uninstall -InstallRoot $installRoot
    if ($LASTEXITCODE -ne 0) { throw '5.1 uninstall failed' }
    if (-not [IO.File]::Exists($config)) { throw 'Uninstall removed user configuration' }
    $bad = Join-Path $root 'invalid.zip'
    [IO.File]::WriteAllText($bad, 'interrupted download')
    [IO.File]::WriteAllText(($bad + '.sha256'), (('0' * 64) + '  invalid.zip'))
    & $legacy -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $pathTest -Installer $installer -PackagePath $bad -InstallRoot $installRoot -ConfigRoot $configRoot -CoreModules $coreModules -BadChecksum
    if ($LASTEXITCODE -ne 0 -or [IO.File]::Exists((Join-Path $installRoot 'blueberry.exe'))) { throw 'Checksum or module path check failed' }
    Write-Output 'PowerShell 5.1 installation and cross-runtime lifecycle passed.'
} finally {
    $env:TEMP = $previousTemp
    $env:TMP = $previousTmp
    $env:LOCALAPPDATA = $previousLocal
    $env:APPDATA = $previousRoaming
    $resolved = [IO.Path]::GetFullPath($root)
    $allowed = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\','/') + [IO.Path]::DirectorySeparatorChar
    if ($resolved.StartsWith($allowed, [StringComparison]::OrdinalIgnoreCase)) { Remove-Item -LiteralPath $resolved -Recurse -Force }
}
