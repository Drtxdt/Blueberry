# Session-scoped only. pwsh has already loaded PSReadLine before running -File.
try {
    if ([Microsoft.PowerShell.PSConsoleReadLine]::EditorIntegrationPatch -ne 'blueberry-editor-v1.10') {
        throw 'Another PSReadLine module was loaded first.'
    }
    $null = [Reflection.Assembly]::LoadFrom("$PSScriptRoot/UnixBridge.dll")
    $global:BlueberryUnixEditor = [Blueberry.UnixBridge]::new(
        $env:BLUEBERRY_EDITOR_SOCKET, $env:BLUEBERRY_BIN,
        '@SESSION_KEYS@', '@EXPAND@', '@WORKBENCH@', [bool]@AUTO@)
} catch {
    Write-Warning "Blueberry: $($_.Exception.Message) Native editing is active. Retry with --no-profile or --integration native."
} finally {
    # Keep changes made by the user's profile. Nested shells must not load our editor.
    $env:PSModulePath = ($env:PSModulePath.Split(':').Where({ $_ -cne "$PSScriptRoot/modules" })) -join ':'
}
