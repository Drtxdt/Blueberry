# Session-scoped only. pwsh has already loaded PSReadLine before running -File.
try {
    $null = [Reflection.Assembly]::LoadFrom("$PSScriptRoot/UnixBridge.dll")
    $global:BlueberryUnixEditor = [Blueberry.UnixBridge]::Start(
        $PSScriptRoot, 'blueberry-editor-v1.13', '@SESSION_KEYS@', '@EXPAND@', '@WORKBENCH@', @AUTO@)
} catch {
    # Also clean up if the assembly or its dependencies could not load.
    if ($env:PSModulePath) {
        $env:PSModulePath = ($env:PSModulePath.Split(':').Where({ $_ -cne "$PSScriptRoot/modules" })) -join ':'
    }
    Write-Warning "Blueberry: $($_.Exception.Message) Native editing is active. Retry with --no-profile or --integration native."
}
