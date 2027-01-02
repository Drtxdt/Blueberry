[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$PreviousExecutable
)
$ErrorActionPreference = 'Stop'
$folder = Join-Path $PSScriptRoot ('..\target\next-verify-' + [Guid]::NewGuid().ToString('N'))
$install = & "$PSScriptRoot\prepare-development.ps1" -Source $PreviousExecutable -Destination $folder -Channel Next
if ($LASTEXITCODE) { throw 'Installation failed' }
$exe = Join-Path $folder 'blueberry-next.exe'
$old = (Get-FileHash -LiteralPath $exe).Hash
$new = (Get-FileHash -LiteralPath $Executable).Hash
if ($old -eq $new) { throw 'Choose distinct old and new builds' }
$data = Join-Path $folder 'config\workbench.json'
[IO.File]::WriteAllText($data, 'untouched')
$config = Join-Path $folder 'config\config.toml'
# Both the public beta and Next support this schema. A newer-only field
# is expected to block rollback rather than silently rewriting user data.
[IO.File]::WriteAllText($config, "schema_version = 2`n[history]`nrecord = false`n", [Text.UTF8Encoding]::new($false))
$preserve = @{}
foreach ($path in @($config, $data, (Join-Path $folder 'Blueberry-Next.cmd'))) {
    $preserve[$path] = (Get-FileHash -LiteralPath $path).Hash
}
$update = Join-Path $PSScriptRoot 'update-next.ps1'
foreach ($bad in @('SourceSHA256','InstalledSHA256')) {
    $params = @{Source=$Executable; Destination=$folder; SourceSHA256=$new; InstalledSHA256=$old}
    $params[$bad] = '0' * 64
    $refused = $false
    try { & $update @params } catch { $refused = $true }
    if (!$refused -or (Get-FileHash -LiteralPath $exe).Hash -ne $old) { throw "Expected rejection for $bad" }
}
$receipt = & $update -Source $Executable -Destination $folder -SourceSHA256 $new -InstalledSHA256 $old
if ((Get-FileHash $exe).Hash -ne $new -or (Get-FileHash $receipt.Backup).Hash -ne $old) { throw 'Upgrade failed' }
$valid = [IO.File]::ReadAllBytes($config)
[IO.File]::AppendAllText($config, "[broken")
$refused = $false
try { & $update -Source $receipt.Backup -Destination $folder -SourceSHA256 $old -InstalledSHA256 $new 2>&1 | Out-Null }
catch { $refused = $true }
if (!$refused -or (Get-FileHash $exe).Hash -ne $new) { throw 'Invalid configuration changed Next' }
[IO.File]::WriteAllBytes($config, $valid)
& $update -Source $receipt.Backup -Destination $folder -SourceSHA256 $old -InstalledSHA256 $new
if ((Get-FileHash $exe).Hash -ne $old) { throw 'Rollback failed' }
foreach ($entry in $preserve.GetEnumerator()) {
    if ((Get-FileHash -LiteralPath $entry.Key).Hash -ne $entry.Value) { throw "Changed file $($entry.Key)" }
}
'Next clean install, stale-hash refusal, update, rollback and data preservation passed'
