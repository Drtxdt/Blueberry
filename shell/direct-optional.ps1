# Dot-sourced in the original bootstrap scope only when needed.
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
if (($env:BLUEBERRY_RECORD -eq '1' -or $env:BLUEBERRY_OBSERVE -eq '1') -and [Blueberry.Direct.Bridge]::EditorHooks) {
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
