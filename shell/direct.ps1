# Single-layer bootstrap. The assembly is built with the EXE, never compiled
# during product startup. The editing thread owns every console write.
param([string]$EditorManifest)
$blueberryDirectScriptEnter = if ($env:BLUEBERRY_DIRECT_TRACE -eq '1') { [Diagnostics.Stopwatch]::GetTimestamp() } else { 0 }
$null = [Reflection.Assembly]::LoadFrom("$PSScriptRoot\direct-bridge.dll")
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
if ($env:BLUEBERRY_NO_HISTORY -eq '1') { Set-PSReadLineOption -HistorySaveStyle SaveNothing }
elseif ($env:BLUEBERRY_INLINE_HISTORY -eq '1' -and (Get-Command Set-PSReadLineOption).Parameters.ContainsKey('PredictionViewStyle')) {
    try { Set-PSReadLineOption -PredictionSource History -PredictionViewStyle InlineView -ErrorAction Stop }
    catch { Write-Verbose $_ }
}
# Keep startup independent of the management cmdlets. Loading them just to
# clear a missing switch is especially expensive in Windows PowerShell 5.1.
$env:BLUEBERRY_INLINE_HISTORY = $null
$blueberryDirectModuleLoaded = if ($blueberryDirectScriptEnter) { [Diagnostics.Stopwatch]::GetTimestamp() } else { 0 }
[Blueberry.Direct.Bridge]::Initialize([Microsoft.PowerShell.PSConsoleReadLine], $env:BLUEBERRY_PIPE_NAME, $env:BLUEBERRY_TOKEN, $PSVersionTable.PSVersion.ToString(), $blueberryDirectModule.Version.ToString())
if ($blueberryDirectScriptEnter) {
    if ($blueberryDirectCommandEnter) { [Blueberry.Direct.Bridge]::StartupPoint('direct_command_enter', $blueberryDirectCommandEnter) }
    if ($blueberryDirectExplicitModuleReady) { [Blueberry.Direct.Bridge]::StartupPoint('direct_explicit_module_ready', $blueberryDirectExplicitModuleReady) }
    [Blueberry.Direct.Bridge]::StartupPoint('direct_script_enter', $blueberryDirectScriptEnter)
    [Blueberry.Direct.Bridge]::StartupPoint('direct_module_lookup', $blueberryDirectModuleLookup)
    [Blueberry.Direct.Bridge]::StartupPoint('direct_module_imported', $blueberryDirectModuleImported)
    [Blueberry.Direct.Bridge]::StartupPoint('direct_module_loaded', $blueberryDirectModuleLoaded)
    [Blueberry.Direct.Bridge]::StartupPoint('direct_assembly_loaded', $blueberryDirectAssemblyLoaded)
}
if (-not [Blueberry.Direct.Bridge]::EditorHooks) {
    Write-Warning ('Blueberry direct 兼容模式：' + [Blueberry.Direct.Bridge]::EditorFallbackReason)
    # Compatibility only: stock PSReadLine processes this queue on its idle timer.
    $global:BlueberryDirectSubscription = Register-ObjectEvent -InputObject ([Blueberry.Direct.Bridge]::Events) -EventName FrameAvailable -SourceIdentifier Blueberry.Direct.Frame -SupportEvent -Action {
        $null = [Blueberry.Direct.Bridge]::Refresh()
    }
    $global:BlueberryDirectReadLine = $function:global:PSConsoleHostReadLine
    $global:BlueberryDirectHistoryPath = if ($env:BLUEBERRY_NO_HISTORY -eq '1') { $null } else { (Get-PSReadLineOption).HistorySavePath }
    function global:PSConsoleHostReadLine {
        $env:BLUEBERRY_NATIVE_ARGUMENT_MODE = if ($PSVersionTable.PSVersion -lt [version]'7.3') { 'Legacy' } else { [string]$PSNativeCommandArgumentPassing }
        [Blueberry.Direct.Bridge]::Begin($ExecutionContext.SessionState.Path.CurrentFileSystemLocation.Path, $global:BlueberryDirectHistoryPath)
        try { & $global:BlueberryDirectReadLine }
        finally { [Blueberry.Direct.Bridge]::End() }
    }
}
# PSReadLine receives the previous command's status as the first operation
# of PSConsoleHostReadLine. Observe only its accepted return value. In-flight
# edits and cancelled buffers never enter the opt-in journal.
if ($env:BLUEBERRY_RECORD -eq '1' -and [Blueberry.Direct.Bridge]::EditorHooks) {
    $global:BlueberryAcceptedLine = $null
    $global:BlueberryAcceptedCwd = $null
    $global:BlueberryOriginalReadLine = $function:global:PSConsoleHostReadLine
    $global:BlueberryHasStatus = [Microsoft.PowerShell.PSConsoleReadLine].GetMethods().Where({
        $_.Name -eq 'ReadLine' -and $_.GetParameters().Length -eq 3 -and $_.GetParameters()[2].Name -eq 'lastRunStatus'
    }).Count -gt 0
    function global:PSConsoleHostReadLine {
        [System.Diagnostics.DebuggerHidden()]
        param()
        $lastRunStatus = $?
        Microsoft.PowerShell.Core\Set-StrictMode -Off
        if ($global:BlueberryAcceptedLine) {
            [Blueberry.Direct.Bridge]::Accepted($global:BlueberryAcceptedLine, $global:BlueberryAcceptedCwd, $lastRunStatus)
            $global:BlueberryAcceptedLine = $null
        }
        $global:BlueberryAcceptedCwd = $ExecutionContext.SessionState.Path.CurrentFileSystemLocation.Path
        if ($global:BlueberryHasStatus) {
            $global:BlueberryAcceptedLine = [Microsoft.PowerShell.PSConsoleReadLine]::ReadLine($host.Runspace, $ExecutionContext, $lastRunStatus)
        } else {
            $global:BlueberryAcceptedLine = & $global:BlueberryOriginalReadLine
        }
        $global:BlueberryAcceptedLine
    }
}
$env:BLUEBERRY_RECORD = $null
# Keep the originally loaded module, but do not expose the private search root
# to external PowerShell programs launched from this session.
[Blueberry.Direct.Bridge]::PublishEnvironment()
if (-not [Blueberry.Direct.Bridge]::AutomaticMenu) {
    Write-Warning ('Blueberry 自动菜单已停用：' + [Blueberry.Direct.Bridge]::DisabledReason)
}
