# Single-layer bootstrap. The assembly is built with the EXE, never compiled
# during product startup. The editing thread owns every console write.
param([string]$EditorManifest)
$blueberryDirectScriptEnter = if ($env:BLUEBERRY_DIRECT_TRACE -eq '1') { [Diagnostics.Stopwatch]::GetTimestamp() } else { 0 }
# The private Desktop manifest requires the bridge before this script runs.
# Core and sessions which loaded another editor still need the explicit load.
if (-not ('Blueberry.Direct.Bridge' -as [type])) {
    $null = [Reflection.Assembly]::LoadFrom("$PSScriptRoot\direct-bridge.dll")
}
$blueberryDirectAssemblyLoaded = if ($blueberryDirectScriptEnter) { [Diagnostics.Stopwatch]::GetTimestamp() } else { 0 }
[Blueberry.Direct.Bridge]::PrepareStartup()
$blueberryDirectModule = Get-Module PSReadLine
$blueberryDirectModuleLookup = if ($blueberryDirectScriptEnter) { [Diagnostics.Stopwatch]::GetTimestamp() } else { 0 }
if (-not $blueberryDirectModule) {
    if ($EditorManifest) {
        try { Import-Module -Name $EditorManifest -ErrorAction Stop }
        catch { Import-Module PSReadLine -ErrorAction Stop }
    } else {
        Import-Module PSReadLine -ErrorAction Stop
    }
    $blueberryDirectModule = Get-Module PSReadLine
}
# Profiles can import more than one manifest with this name. The command's
# owning module identifies the loaded editor rather than an array of labels.
if ($blueberryDirectModule -is [array]) {
    $blueberryDirectModule = (Get-Command Get-PSReadLineOption -CommandType Cmdlet -ErrorAction Stop).Module
}
$blueberryDirectModuleImported = if ($blueberryDirectScriptEnter) { [Diagnostics.Stopwatch]::GetTimestamp() } else { 0 }
[Blueberry.Direct.Bridge]::PrepareDirectEditor([Microsoft.PowerShell.PSConsoleReadLine])
if ($env:BLUEBERRY_NO_HISTORY -eq '1') { Set-PSReadLineOption -HistorySaveStyle SaveNothing }
elseif ($env:BLUEBERRY_INLINE_HISTORY -eq '1' -and (Get-Command Set-PSReadLineOption).Parameters.ContainsKey('PredictionViewStyle')) {
    try { Set-PSReadLineOption -PredictionSource History -PredictionViewStyle InlineView -ErrorAction Stop }
    catch { Write-Verbose $_ }
}
$blueberryDirectModuleLoaded = if ($blueberryDirectScriptEnter) { [Diagnostics.Stopwatch]::GetTimestamp() } else { 0 }
$blueberryEntryAlias = [Blueberry.Direct.Bridge]::StartDirect([Microsoft.PowerShell.PSConsoleReadLine], $PSVersionTable, $blueberryDirectModule.Version)
if ($blueberryDirectScriptEnter) {
    if ($blueberryDirectCommandEnter) { [Blueberry.Direct.Bridge]::StartupPoint('direct_command_enter', $blueberryDirectCommandEnter) }
    if ($blueberryDirectExplicitModuleReady) { [Blueberry.Direct.Bridge]::StartupPoint('direct_explicit_module_ready', $blueberryDirectExplicitModuleReady) }
    [Blueberry.Direct.Bridge]::StartupPoint('direct_script_enter', $blueberryDirectScriptEnter)
    [Blueberry.Direct.Bridge]::StartupPoint('direct_module_lookup', $blueberryDirectModuleLookup)
    [Blueberry.Direct.Bridge]::StartupPoint('direct_module_imported', $blueberryDirectModuleImported)
    [Blueberry.Direct.Bridge]::StartupPoint('direct_module_loaded', $blueberryDirectModuleLoaded)
    [Blueberry.Direct.Bridge]::StartupPoint('direct_assembly_loaded', $blueberryDirectAssemblyLoaded)
}
if ([Blueberry.Direct.Bridge]::NeedsOptionalSetup) {
    try { . "$PSScriptRoot\direct-optional.ps1" }
    finally {
        $env:BLUEBERRY_RECORD = $null
        $env:BLUEBERRY_OBSERVE = $null
    }
}
if ($blueberryEntryAlias) {
    try { Set-Alias -Scope Global -Name $blueberryEntryAlias -Value $env:BLUEBERRY_DEV_ENTRY }
    finally { $env:BLUEBERRY_DEV_ENTRY = $null }
}
if (-not [Blueberry.Direct.Bridge]::AutomaticMenu) {
    Write-Warning ('Blueberry 自动菜单已停用：' + [Blueberry.Direct.Bridge]::DisabledReason)
}
