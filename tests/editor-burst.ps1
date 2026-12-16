# Run in the loaded private editor. Inject ConsoleKeyInfo directly because
# ConPTY may remove physical modifier flags when forwarding text as UTF-8.
$ErrorActionPreference = 'Stop'
$editor = [Microsoft.PowerShell.PSConsoleReadLine]
$keyType = $editor.Assembly.GetType('Microsoft.PowerShell.PSKeyInfo', $true)
$fromConsole = $keyType.GetMethod('FromConsoleKeyInfo')
$canGroup = $editor.GetMethod('EditorPrintable', [Reflection.BindingFlags]'NonPublic,Static')
function Assert-BurstKey([char]$c, [ConsoleKey]$code, [bool]$expected, [switch]$shift, [switch]$alt, [switch]$ctrl) {
    $inputKey = [ConsoleKeyInfo]::new($c, $code, $shift.IsPresent, $alt.IsPresent, $ctrl.IsPresent)
    $editorKey = $fromConsole.Invoke($null, @($inputKey))
    if ($canGroup.Invoke($null, @($editorKey)) -ne $expected) {
        throw "Wrong burst boundary for U+$([int]$c) with $($inputKey.Modifiers)"
    }
}
# Desktop CLR has no named zero member for a Unicode console record.
$noKey = [Enum]::ToObject([ConsoleKey], 0)
foreach ($c in '!@#$%^&*()_+{}|:<>?'.ToCharArray()) {
    Assert-BurstKey $c $noKey $true
    Assert-BurstKey $c $noKey $false -Shift
}
Assert-BurstKey 'a' A $true
Assert-BurstKey 'A' A $false
Assert-BurstKey ' ' Spacebar $true
Assert-BurstKey ' ' Spacebar $false -Ctrl
Assert-BurstKey 'a' A $false -Alt
Assert-BurstKey '@' D2 $false -Alt -Ctrl
Assert-BurstKey ([char]0x4e2d) $noKey $true
Assert-BurstKey ([char]0xd83d) $noKey $false
Assert-BurstKey ([char]0xde00) $noKey $false
Assert-BurstKey ([char]13) Enter $false
Assert-BurstKey ([char]0) LeftArrow $false
[Console]::WriteLine('BURST-BOUNDARIES-OK')
