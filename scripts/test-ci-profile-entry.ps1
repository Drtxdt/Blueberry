[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Shell,
    [Parameter(Mandatory)][string]$Executable,
    [string]$ProbeExecutable,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateRange(1, 1000)][int]$Pairs = 2,
    [ValidateSet('ambient', 'cold', 'warm')][string]$CacheState = 'ambient',
    [switch]$Formal,
    [switch]$Dedicated,
    [switch]$CompareEntries
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
if ($Formal -and $Pairs -lt 30) { throw 'Formal profile measurement requires at least 30 pairs.' }
if ($Formal -and $CacheState -eq 'ambient') { throw 'Formal profile measurement must identify an isolated cold or warm cache.' }
if ($CompareEntries -and ($Formal -or $CacheState -eq 'ambient' -or $Pairs % 2)) { throw 'Entry attribution requires an even number of diagnostic pairs and an isolated cache.' }
# PS5.1 resolves its system PSHOME even when its EXE is copied. Only a
# disposable GitHub-hosted account may use its actual per-user profile here.
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'This fixture requires a disposable GitHub-hosted Windows runner.'
}
$Shell=if (Test-Path -LiteralPath $Shell -PathType Leaf) { (Resolve-Path -LiteralPath $Shell).Path } else { (Get-Command $Shell -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source }
$Executable=(Resolve-Path -LiteralPath $Executable).Path
$ProbeExecutable=if ($ProbeExecutable) { (Resolve-Path -LiteralPath $ProbeExecutable).Path } else { $Executable }
$root=[IO.Path]::GetFullPath($OutputDirectory)
if (Test-Path -LiteralPath $root) { throw 'Evidence directory must be new.' }
$null=New-Item -ItemType Directory -Path $root
$profilePath=[string](& $Shell -NoProfile -NonInteractive -Command '$PROFILE.CurrentUserCurrentHost')
if ($LASTEXITCODE -ne 0 -or -not [IO.Path]::IsPathRooted($profilePath)) { throw 'Cannot resolve automatic profile.' }
$profilePath=[IO.Path]::GetFullPath($profilePath.Trim())
$userRoot=[IO.Path]::GetFullPath($env:USERPROFILE).TrimEnd('\')+'\'
if (-not $profilePath.StartsWith($userRoot,[StringComparison]::OrdinalIgnoreCase)) { throw 'Profile is outside the disposable runner account.' }
$existed=Test-Path -LiteralPath $profilePath -PathType Leaf
if ($existed -and ((Get-Item -LiteralPath $profilePath -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Profile is a link.' }
[byte[]]$original=@()
if ($existed) { $original=@([IO.File]::ReadAllBytes($profilePath)) }
if ($existed) { [IO.File]::WriteAllBytes((Join-Path $root 'original-profile.bin'),$original) }
$prepared=Join-Path $root 'managed-profile.ps1'
[IO.File]::WriteAllText($prepared,'',[Text.UTF8Encoding]::new($true))
$savedNoHistory=$env:BLUEBERRY_NO_HISTORY
try {
    # Select the same pinned editor at install time as in the measured shell.
    $env:BLUEBERRY_NO_HISTORY='1'
    & $Executable startup enable --profile $prepared
    $enableExit=$LASTEXITCODE
} finally { $env:BLUEBERRY_NO_HISTORY=$savedNoHistory }
if ($enableExit -ne 0) { throw 'Measured executable could not generate its startup profile.' }
$text=[IO.File]::ReadAllText($prepared).Replace('& $blueberryAutoExe run --shell $blueberryAutoShell','& $blueberryAutoExe run --data-dir $env:BLUEBERRY_PROFILE_PROBE_DATA --shell $blueberryAutoShell')
# The bridge payload identifies same-process startup even if the bootstrap
# splits service launch and editor attachment. Also recognize older builds.
$attached = ($text.Contains('::StartProfile(') -or $text.Contains('blueberry-profile-bridge.dll') -or
    $text.Contains('::AttachProfile(') -or $text.Contains('profile-service '))
if (-not $attached) { $text += "`r`nif (`$env:BLUEBERRY_ACTIVE -ne '1' -and `$env:BLUEBERRY_PROFILE_PROBE_DATA) { [Environment]::Exit([int]`$LASTEXITCODE) }`r`n" }
[IO.File]::WriteAllText($prepared,$text,[Text.UTF8Encoding]::new($true))
$expectedHash=(Get-FileHash -LiteralPath $prepared).Hash
$fixture=Join-Path $root 'blueberry-profile-probe.json'
[ordered]@{
    managed_editor_root=if ($attached) { Join-Path $root 'Modules' } else { $null }
    schema=1
    shell=$Shell
    shell_sha256=(Get-FileHash -LiteralPath $Shell).Hash
    executable=$Executable
    executable_sha256=(Get-FileHash -LiteralPath $Executable).Hash
    profile=$profilePath
    profile_sha256=$expectedHash
    managed_block=if ($attached) { 'generated same-shell Profile and installed user module' } else { 'legacy child-shell Profile with isolated data directory' }
    observed_entry='PowerShell automatic CurrentUserCurrentHost profile on disposable GitHub-hosted account'
} | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $fixture -Encoding utf8
$parent=Split-Path -Parent $profilePath
$null=New-Item -ItemType Directory -Path $parent -Force
$installed=$false
try {
    [IO.File]::WriteAllBytes($profilePath,[IO.File]::ReadAllBytes($prepared))
    $installed=$true
    $reportPath=Join-Path $root $(if ($Formal) { 'startup.json' } else { 'diagnostic.json' })
    if ($CompareEntries) {
        & python (Join-Path $PSScriptRoot 'measure-startup-entries.py') --shell $Shell --executable $Executable --probe $ProbeExecutable --fixture $fixture --output (Join-Path $root 'entries') --pairs $Pairs --cache $CacheState --trace
    } else {
        $entryArguments = if ($Dedicated) { @() } else { @('--profile-entry','--profile-fixture',$fixture) }
        & $ProbeExecutable product-probe --host-executable $Executable --shell $Shell @entryArguments --iterations $Pairs --cache-state $CacheState --output $reportPath
    }
    if ($LASTEXITCODE -ne 0) { throw 'Automatic profile entry probe failed.' }
    if ($Formal) {
        $report=Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json
        if ($report.diagnostic_only -ne $false -or $report.build -ne 'release' -or
            $report.trace -ne 'disabled' -or $report.iterations -ne $Pairs -or
            $report.actual_entry -ne $(if ($Dedicated) { 'direct_executable' } else { 'isolated_automatic_profile' }) -or
            $report.local_cache_state -ne $CacheState -or $report.local_appdata_isolated -ne $true -or
            @($report.paired_first_input_delta.samples).Count -ne $Pairs) {
            throw 'Profile report is incomplete or not eligible for formal timing.'
        }
    }
} finally {
    if ($installed) {
        if ((Get-FileHash -LiteralPath $profilePath).Hash -ne $expectedHash) { throw 'Profile changed during test; evidence retained without overwriting an unrelated change.' }
        if ($existed) { [IO.File]::WriteAllBytes($profilePath,$original) }
        else { Remove-Item -LiteralPath $profilePath -Force }
        $restored=if ($existed) {
            (Get-FileHash -LiteralPath $profilePath).Hash -eq (Get-FileHash -LiteralPath (Join-Path $root 'original-profile.bin')).Hash
        } else { -not (Test-Path -LiteralPath $profilePath) }
        [ordered]@{schema=1;profile=$profilePath;original_existed=$existed;restored=$restored} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $root 'restoration.json') -Encoding utf8
        if (-not $restored) { throw 'Runner profile restoration failed.' }
    }
    if ($attached) {
        & $Executable startup disable --profile $prepared
        if ($LASTEXITCODE) { throw 'Could not restore the staged module' }
    }
}
