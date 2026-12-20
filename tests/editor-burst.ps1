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
# These synthetic records exercise the readiness hint. Key-up, resize and
# chord records must never cause a read that expects an extra printable key.
$recordType = $editor.GetNestedType('EditorInputRecord', [Reflection.BindingFlags]::NonPublic)
$flags = [Reflection.BindingFlags]'Instance,NonPublic'
$ready = $editor.GetMethod('EditorReadyPrefix', [Reflection.BindingFlags]'NonPublic,Static')
if ([Runtime.InteropServices.Marshal]::SizeOf([type]$recordType) -ne 20) { throw 'Unexpected INPUT_RECORD layout' }
$records = [Array]::CreateInstance($recordType, 4)
function Set-ProbeRecord([int]$index, [hashtable]$changes) {
    $item = [Activator]::CreateInstance($recordType)
    $values = @{Kind=1; Down=1; Key=65; Text=97; State=0; Repeat=1}
    foreach ($k in $changes.Keys) { $values[$k]=$changes[$k] }
    foreach ($k in $values.Keys) {
        $field=$recordType.GetField($k, $flags)
        $field.SetValue($item, [Convert]::ChangeType($values[$k],$field.FieldType))
    }
    $records.SetValue($item,$index)
}
function Assert-ReadyPrefix([int]$expected) {
    $params = [object[]]::new(2)
    $params[0] = $records
    $params[1] = [uint32]$records.Length
    if ($ready.Invoke($null, $params) -ne $expected) { throw "Wrong ready key count, expected $expected" }
}
Set-ProbeRecord 0 @{}
Set-ProbeRecord 1 @{Down=0;Text=0}
Set-ProbeRecord 2 @{Key=32;Text=32}
Set-ProbeRecord 3 @{Key=189;Text=45}
Assert-ReadyPrefix 3
foreach ($changes in @(@{Kind=4}, @{Down=0}, @{Repeat=2}, @{Key=18}, @{Text=0}, @{Text=13},
                      @{Text=65}, @{Text=0x4e2d}, @{Text=0xd83d}, @{State=2}, @{State=8}, @{State=16})) {
    Set-ProbeRecord 2 $changes
    Assert-ReadyPrefix 1
}
Set-ProbeRecord 0 @{Down=0}
Assert-ReadyPrefix 0
[Console]::WriteLine('BURST-BOUNDARIES-OK')
