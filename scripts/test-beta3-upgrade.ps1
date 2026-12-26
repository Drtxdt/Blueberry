# Use the exact public beta bootstrap and assets, including its optional component.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BaselineDirectory,
    [Parameter(Mandatory)][string]$PackagePath,
    [Parameter(Mandatory)][string]$Executable
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
function Get-BetaAsset([string]$Name, [string]$Digest) {
    $item = (Resolve-Path -LiteralPath (Join-Path $BaselineDirectory $Name)).ProviderPath
    if ((Get-FileHash -LiteralPath $item).Hash -ne $Digest) { throw "Beta 3 asset changed: $Name" }
    return $item
}
$installer = Get-BetaAsset 'install.ps1' '53E28F67EA3A713754D14EB624764630D6E50B3ABB89B73F2E2052A20EA82FAD'
$beta = Get-BetaAsset 'blueberry-v1.0.0-beta.3-windows-x64.zip' 'A836B99798F19E00EDE9A0D766EEE5162FDE7CAD5087F7A17B911330B0315C68'
$component = Get-BetaAsset 'blueberry-terminal-component-v1.24.12741.0-native4-b1a2d3f-windows-x64.zip' 'AC388C21E2D1DA91E7433ACF969B792F86232D4AED9F72376CF523B8E9596E4F'
$evidence = Join-Path $PSScriptRoot ('..\target\beta3-upgrade-' + [Guid]::NewGuid().ToString('N'))
$root = Join-Path $evidence 'Blueberry test'
$config = Join-Path $evidence 'config'
$profilePath = Join-Path $evidence 'profile.ps1'
$manager = Join-Path $PSScriptRoot 'manage-install.ps1'
$exe = Join-Path $root 'blueberry.exe'
$oldLocal = $env:LOCALAPPDATA
$oldRoaming = $env:APPDATA
$oldPath = [Environment]::GetEnvironmentVariable('PATH','User')
try {
    $env:LOCALAPPDATA = Join-Path $evidence 'local'
    $env:APPDATA = Join-Path $evidence 'roaming'
    [IO.Directory]::CreateDirectory($evidence) | Out-Null
    & $installer -PackagePath $beta -InstallRoot $root -ConfigRoot $config -NoPrompt -NoPath
    if (!$?) { throw 'Beta bootstrap failed' }
    $prior = (Get-FileHash -LiteralPath $exe).Hash
    & "$PSScriptRoot\test-update-next.ps1" -PreviousExecutable $exe -Executable $Executable
    $settings = Join-Path $config 'config.toml'
    $template = Join-Path $config 'workbench-fixture.json'
    [IO.File]::AppendAllText($settings, [Environment]::NewLine + '# retained')
    [IO.File]::WriteAllText($template, '{"fixture":"user-owned"}')
    [IO.File]::WriteAllText($profilePath, '# original profile' + [Environment]::NewLine)
    $original = (Get-FileHash $profilePath).Hash
    & $exe startup enable --profile $profilePath
    if ($LASTEXITCODE) { throw 'Enable beta startup failed' }
    & $exe terminal install --install-root $root --package $component
    if ($LASTEXITCODE) { throw 'Install optional beta component failed' }
    $preserve = @{}
    foreach ($file in $settings, $template, (Join-Path $root 'components/terminal/component-state.json'), (Join-Path $root 'registration.json')) {
        $preserve[$file] = (Get-FileHash -LiteralPath $file).Hash
    }
    foreach ($action in 'Upgrade','Rollback','Upgrade') {
        $options = @{Action=$action; InstallRoot=$root}
        if ($action -eq 'Upgrade') { $options.PackagePath = $PackagePath }
        & $manager @options
        if (!$?) { throw "Beta maintenance failed: $action" }
        if (((Get-FileHash $exe).Hash -eq $prior) -ne ($action -eq 'Rollback')) { throw 'Wrong installed executable' }
        $install = Get-Content -LiteralPath (Join-Path $root 'install.json') -Raw | ConvertFrom-Json
        foreach ($file in $install.managed_hashes.PSObject.Properties) {
            if ((Get-FileHash -LiteralPath (Join-Path $root $file.Name)).Hash -ne $file.Value) { throw 'Installed file changed' }
        }
        foreach ($file in $preserve.GetEnumerator()) {
            if ((Get-FileHash -LiteralPath $file.Key).Hash -ne $file.Value) { throw "Changed file $($file.Key)" }
        }
        if ((Get-FileHash $profilePath).Hash -eq $original -or
            ![IO.File]::ReadAllText($profilePath).Contains('# original profile')) { throw 'Lost startup choice or user settings' }
        & $exe startup disable --profile $profilePath --owned-only
        if ($LASTEXITCODE -or (Get-FileHash $profilePath).Hash -ne $original) { throw 'Cannot restore original profile' }
        & $exe startup enable --profile $profilePath
        if ($LASTEXITCODE) { throw 'Cannot reenable startup' }
    }
    & $exe terminal uninstall --install-root $root
    if ($LASTEXITCODE) { throw 'Cannot uninstall the optional component' }
    & $manager -Action Uninstall -InstallRoot $root
    if (!$? -or (Get-FileHash $profilePath).Hash -ne $original -or
        (Get-FileHash $template).Hash -ne $preserve[$template] -or
        (Get-FileHash $settings).Hash -ne $preserve[$settings] -or
        [Environment]::GetEnvironmentVariable('PATH','User') -cne $oldPath) { throw 'Beta cleanup changed user data' }
    'Public beta.3 install, upgrade, rollback, re-upgrade and uninstall passed'
} finally {
    $env:LOCALAPPDATA = $oldLocal
    $env:APPDATA = $oldRoaming
}
