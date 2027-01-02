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
# Only ordinary, unbound input may reuse the fixed synthetic table. Compare
# both the normalized chord and the value that would reach native dispatch.
$mapKey = $editor.GetMethod('EditorMapKey', [Reflection.BindingFlags]'NonPublic,Static')
$resolveKey = $editor.GetMethod('EditorResolveKey', [Reflection.BindingFlags]'NonPublic,Static')
$originalResolve = $keyType.GetMethod('AsConsoleKeyInfo')
$lookup = [object[]]::new(2)
$lookup[1] = [bool[]]::new(127)
$shared = 0
foreach ($index in 32..126) {
    $first = $null
    foreach ($vk in 0,32,48,57,65,90,186,192,219,222) {
        $lookup[0] = [ConsoleKeyInfo]::new([char]$index, [Enum]::ToObject([ConsoleKey],$vk), $false, $false, $false)
        $original = $fromConsole.Invoke($null, @($lookup[0]))
        $mapped = $mapKey.Invoke($null, $lookup)
        if (-not $mapped.Equals($original) -or $mapped.Shift -or $mapped.Control -or $mapped.Alt) {
            throw "Wrong normalized ASCII key $index / $vk"
        }
        $lookup[0] = $mapped
        $resolved = $resolveKey.Invoke($null, $lookup)
        if (-not $resolved.Equals($originalResolve.Invoke($original, $null))) {
            throw "Wrong dispatched ASCII key $index / $vk"
        }
        if ($vk -eq 0) { $first = $mapped; continue }
        $eligible = $index -lt 65 -or $index -gt 90
        if ([object]::ReferenceEquals($first, $mapped) -ne $eligible) {
            throw "Unexpected key sharing $index / $vk"
        }
    }
    if ($index -ge 65 -and $index -le 90) { continue }
    $shared++
    $lookup[0] = [ConsoleKeyInfo]::new([char]$index, $noKey, $false, $false, $false)
    $lookup[1][$index] = $true
    if ([object]::ReferenceEquals($first, $mapKey.Invoke($null, $lookup))) { throw "Shared bound key $index" }
    $lookup[1][$index] = $false
    if ([object]::ReferenceEquals($first, $mapKey.Invoke($null, @($lookup[0], $null)))) { throw "Shared inactive key $index" }
}
if ($shared -ne 69) { throw 'Wrong size of the fixed input set' }
foreach ($sample in @(
    [ConsoleKeyInfo]::new('a', 'A', $true, $false, $false)
    [ConsoleKeyInfo]::new('@', 'D2', $false, $true, $true)
    [ConsoleKeyInfo]::new('x', 'X', $false, $false, $true)
    [ConsoleKeyInfo]::new('b', 'B', $false, $true, $false)
    [ConsoleKeyInfo]::new('x', 'LeftArrow', $false, $false, $false)
    [ConsoleKeyInfo]::new([char]0x4e2d, $noKey, $false, $false, $false)
    [ConsoleKeyInfo]::new([char]0xd83d, $noKey, $false, $false, $false)
    [ConsoleKeyInfo]::new([char]0xde00, $noKey, $false, $false, $false)
    [ConsoleKeyInfo]::new([char]0x301, $noKey, $false, $false, $false)
)) {
    $lookup[0] = $sample
    $first = $mapKey.Invoke($null, $lookup)
    $next = $mapKey.Invoke($null, $lookup)
    if ([object]::ReferenceEquals($first, $next) -or -not $first.Equals($fromConsole.Invoke($null, @($sample)))) {
        throw 'Special input changed or reused a synthetic key'
    }
}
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

# Recheck the queue after the native read. It must start with the
# release of exactly that key, followed by whole unbound pairs.
$pairs = $editor.GetMethod('EditorPairCount', [Reflection.BindingFlags]'NonPublic,Static')
$decode = $editor.GetMethod('EditorRecordKey', [Reflection.BindingFlags]'NonPublic,Static')
$records = [Array]::CreateInstance($recordType, 64)
$bound = [bool[]]::new(127)
Set-ProbeRecord 0 @{}
$head = $records.GetValue(0)
$native = [ConsoleKeyInfo]::new('a', 'A', $false, $false, $false)
function Assert-PairCount([int]$expected, [int]$count=64, [ConsoleKeyInfo]$actual=$native) {
    $params = [object[]]::new(5)
    $params[0]=$head
    $params[1]=$actual
    $params[2]=$records
    $params[3]=[uint32]$count
    $params[4]=$bound
    $found = $pairs.Invoke($null, $params)
    if ($found -ne $expected) { throw "Expected $expected pairs, got $found" }
}
Set-ProbeRecord 0 @{Down=0;Text=0}
for ($i=1; $i -lt 64; $i+=2) {
    Set-ProbeRecord $i @{Key=66;Text=98;State=0x20}
    if ($i -lt 63) { Set-ProbeRecord ($i+1) @{Down=0;Key=66;Text=98;State=0x20} }
}
Assert-PairCount 31
Assert-PairCount 31 63
Assert-PairCount 0 2
Assert-PairCount 2 6
Assert-PairCount 3 7
Assert-PairCount 0 64 ([ConsoleKeyInfo]::new('b','B',$false,$false,$false))
Assert-PairCount 0 64 ([ConsoleKeyInfo]::new('a','A',$false,$true,$false))
$bound[97]=$true
Assert-PairCount 0
$bound[97]=$false
foreach ($changes in @(@{}, @{Down=0;Key=66}, @{Down=0;Text=120}, @{Down=0;State=32}, @{Down=0;Repeat=2})) {
    Set-ProbeRecord 0 $changes
    Assert-PairCount 0
}
Set-ProbeRecord 0 @{Down=0}
Set-ProbeRecord 9 @{}
Set-ProbeRecord 10 @{Down=0;Text=0}
Assert-PairCount 31
foreach ($changes in @(@{Kind=4}, @{Down=0}, @{Repeat=0}, @{Repeat=2}, @{Key=18}, @{Text=0},
                      @{Text=13}, @{Text=65}, @{Text=0x4e2d}, @{Text=0xd83d}, @{State=1},
                      @{State=4}, @{State=16}, @{State=0x100}, @{State=0x400})) {
    Set-ProbeRecord 9 $changes
    Assert-PairCount 4
}
Set-ProbeRecord 9 @{}
foreach ($changes in @(@{}, @{Down=0;Key=66}, @{Down=0;Text=120}, @{Down=0;Kind=4},
                      @{Down=0;State=32}, @{Down=0;Repeat=2})) {
    Set-ProbeRecord 10 $changes
    Assert-PairCount 4
}
Set-ProbeRecord 9 @{Key=32;Text=32}
Set-ProbeRecord 10 @{Down=0;Key=32;Text=0}
$bound[32]=$true
Assert-PairCount 4
$bound[32]=$false
Assert-PairCount 31

# A ConPTY press and release share one key slot. The native read
# consumes the first down, leaving its release and up to 63 pairs.
$records = [Array]::CreateInstance($recordType, 128)
for ($i=0; $i -lt 128; $i++) { Set-ProbeRecord $i @{} }
Assert-ReadyPrefix 64
for ($i=1; $i -lt 128; $i+=2) { Set-ProbeRecord $i @{Down=0} }
Assert-ReadyPrefix 64
for ($i=0; $i -lt 128; $i++) { Set-ProbeRecord $i @{Down=($i % 2)} }
Assert-PairCount 31 64
Assert-PairCount 32 65
Assert-PairCount 62 126
Assert-PairCount 63 127
Assert-PairCount 63 128
Set-ProbeRecord 79 @{Key=81;Text=113}
Set-ProbeRecord 80 @{Down=0;Key=81;Text=113}
$bound[113]=$true
Assert-PairCount 39 128
$bound[113]=$false
Assert-PairCount 63 128
foreach ($changes in @(@{Repeat=2}, @{State=16}, @{Text=0x4e2d}, @{Kind=4})) {
    Set-ProbeRecord 79 $changes
    Assert-PairCount 39 128
}

# If a read completes short or the input changes, use only actual records.
function Read-ProbeKey([hashtable]$changes) {
    Set-ProbeRecord 0 $changes
    $decode.Invoke($null, @($records.GetValue(0)))
}
foreach ($changes in @(@{Kind=4}, @{Down=0}, @{Key=16;Text=0}, @{Key=17;Text=0}, @{Key=18;Text=0},
                      @{Key=0x62;State=2}, @{Down=0;Key=18;Text=0})) {
    if ($null -ne (Read-ProbeKey $changes)) { throw "Got a key from a non-text event" }
}
$changed = Read-ProbeKey @{Key=67;Text=3;State=0x1a}
if ($changed.Key -ne 'C' -or [int]$changed.KeyChar -ne 3 -or [int]$changed.Modifiers -ne 7) {
    throw 'Lost control key or modifier'
}
if ([int](Read-ProbeKey @{Down=0;Key=18;Text=0x4e2d}).KeyChar -ne 0x4e2d) {
    throw 'Lost Alt-numpad input'
}
if (($null -ne (Read-ProbeKey @{Key=18;Text=0x4e2d})) -ne ([Environment]::Version.Major -eq 4)) {
    throw 'Wrong CLR modifier policy'
}
[Console]::WriteLine('BURST-BOUNDARIES-OK')
