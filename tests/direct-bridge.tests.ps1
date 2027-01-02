param([Parameter(Mandatory=$true)][string]$AssemblyPath)
$ErrorActionPreference = 'Stop'
$null = [Reflection.Assembly]::Load([IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $AssemblyPath)))
$contract = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'direct-diagnostics.json') -Raw | ConvertFrom-Json
foreach ($event in $contract.events.PSObject.Properties) {
    foreach ($stage in $event.Value.stages) {
        $diagnostic = [Collections.Generic.Dictionary[string,object]]::new()
        $diagnostic['event']=$event.Name; $diagnostic['stage']=$stage; $diagnostic['qpc']=[long]123
        if (-not [Blueberry.Direct.DiagnosticContract]::Valid($diagnostic)) { throw "Declared diagnostic rejected: $stage" }
        foreach ($field in $event.Value.required_integer_fields) {
            $diagnostic.Remove($field) | Out-Null
            if ([Blueberry.Direct.DiagnosticContract]::Valid($diagnostic)) { throw "Missing diagnostic field accepted: $field" }
            $diagnostic[$field]='invalid'
            if ([Blueberry.Direct.DiagnosticContract]::Valid($diagnostic)) { throw "Invalid diagnostic field accepted: $field" }
            $diagnostic[$field]=[long]123
        }
        $diagnostic['stage']='future_event'
        if ([Blueberry.Direct.DiagnosticContract]::Valid($diagnostic)) { throw 'Unknown diagnostic accepted' }
    }
}
function Assert-Rejected([string]$Text) {
    $rejected = $false
    try { $null = [Blueberry.Direct.Json]::Parse($Text) } catch { $rejected = $true }
    if (-not $rejected) { throw "Invalid protocol JSON accepted: $Text" }
}
$value = [Collections.Generic.Dictionary[string,object]]::new()
$value.Add('text','中文😀👩‍💻' + "`n" + '"\')
$value.Add('revision',[long]9223372036854775807)
$value.Add('enabled',$true)
$roundtrip = [Blueberry.Direct.Json]::Parse([Blueberry.Direct.Json]::Encode($value))
if ($roundtrip['text'] -cne $value['text'] -or $roundtrip['revision'] -ne $value['revision'] -or $roundtrip['enabled'] -ne $true) { throw 'JSON roundtrip changed Unicode or revision' }
$nested = [Collections.Generic.Dictionary[string,object]]::new()
$nested.Add('rows', [object[]]@($value, $null, $false, [object[]]@(), [long]-14))
$wire = [Blueberry.Direct.Json]::Encode($nested)
$decoded = [Blueberry.Direct.Json]::Parse($wire)['rows']
if ($decoded.Count -ne 5 -or $decoded[0]['text'] -cne $value['text'] -or $null -ne $decoded[1] -or $decoded[2] -ne $false -or $decoded[3].Count -ne 0 -or $decoded[4] -ne -14) { throw 'Nested records changed during encoding' }
if ($wire -match '[\x00-\x1f]' -or $wire -cnotmatch '\\u000a') { throw 'Unescaped frame delimiter' }
foreach ($invalid in @('{"id":1,"id":2}', '01', '-01', '1 trailing', '{"id":}', '"\q"', '[1,]', '9223372036854775808')) { Assert-Rejected $invalid }
Assert-Rejected (('[' * 34) + '0' + (']' * 34))
foreach ($invalid in @('"\u0x1B"', '"\u+041"', '"\u00g0"', '"\u004"')) { Assert-Rejected $invalid }
if ([Blueberry.Direct.Json]::Parse('"\u001B[0m\u4e2D\uD83D\ude00"') -cne ([string][char]27+'[0m中😀')) { throw 'ANSI or UTF-16 escape changed' }
# Dictionary overwrites on .NET Core can keep _version unchanged. The audit
# must still detect a custom handler replacing an existing key at equal count.
$modulePath = $env:BLUEBERRY_TEST_PSREADLINE_MODULE
if (-not $modulePath) { $modulePath = 'PSReadLine' }
Import-Module $modulePath
$bridge = [Blueberry.Direct.Bridge]
$flags = [Reflection.BindingFlags]'NonPublic,Static'
# Fractional UTF-8 input at the read boundary, multiple frames in a single
# read, and a wire-size limit that includes the terminating LF.
$linesMethod=$bridge.GetMethod('FrameLines',$flags)
function Read-BridgeFrames([byte[]]$Bytes) {
    $inputStream=[IO.MemoryStream]::new($Bytes)
    try {
        $frames=$linesMethod.Invoke($null,@($inputStream))
        foreach ($frame in $frames) { $frame }
    } finally { $inputStream.Dispose() }
}
$head=('x'*8191)+'中文😀'
$frames=@(Read-BridgeFrames ([Text.Encoding]::UTF8.GetBytes($head+"`nnext`nlast`n")))
if ($frames.Length -ne 3 -or $frames[0] -cne $head -or $frames[1] -cne 'next' -or $frames[2] -cne 'last') { throw 'Split or coalesced frame changed' }
$maxBody='a'*(1024*1024-1)
$full=Read-BridgeFrames ([Text.Encoding]::UTF8.GetBytes($maxBody+"`n"))
if ($full -cne $maxBody) { throw 'Valid full-size frame rejected' }
foreach ($bad in @([byte[]](0xff,10),[byte[]](65),[Text.Encoding]::UTF8.GetBytes($maxBody+"a`n"))) {
    $rejected=$false
    try { $null=Read-BridgeFrames $bad } catch { $rejected=$true }
    if (-not $rejected) { throw 'Malformed, truncated or oversized frame accepted' }
}
$parsed=[Blueberry.Direct.Json]::Parse('["ab\ncd\t字\u4e2d",false,null,true,""]')
if ($parsed[0] -cne "ab`ncd`t字中" -or $parsed[1] -ne $false -or $null -ne $parsed[2] -or $parsed[3] -ne $true -or $parsed[4] -cne '') { throw 'Escapes or JSON literals changed' }
# ANSI rows, nested keys and unescaped values share one parser. A later
# decode must not append a previous row, alias it or leak a prior frame.
$longRow='?'*2049
$sequence='["\u001b[31m'+$longRow+'\u001b[0m","ordinary",{"a\u0062":["\t","\uD83D\uDE00"]},"","z\n"]'
$decodedRows=[Blueberry.Direct.Json]::Parse($sequence)
if ($decodedRows.Count -ne 5 -or $decodedRows[0] -cne ([string][char]27+'[31m'+$longRow+[char]27+'[0m') -or
    $decodedRows[1] -cne 'ordinary' -or $decodedRows[2]['ab'][0] -cne "`t" -or $decodedRows[2]['ab'][1] -cne '😀' -or
    $decodedRows[3] -cne '' -or $decodedRows[4] -cne "z`n") { throw 'Shared JSON escape buffer changed a field' }
Assert-Rejected '["\u001b[0m","\u00q0"]'
if ([Blueberry.Direct.Json]::Parse('"\t"') -cne "`t") { throw 'Failed escape affected another frame' }
$bridge.GetField('api',$flags).SetValue($null,[Microsoft.PowerShell.PSConsoleReadLine])
$bridge.GetField('moduleVersion',$flags).SetValue($null,(Get-Module PSReadLine).Version)
# Manual fallback leaves custom handlers and ordinary character bindings intact.
Set-PSReadLineKeyHandler -Chord Spacebar -Function ForwardChar
Set-PSReadLineKeyHandler -Chord Backspace -ScriptBlock { [Microsoft.PowerShell.PSConsoleReadLine]::Insert('CUSTOM') }
$before = @(Get-PSReadLineKeyHandler)
$arguments = @([Diagnostics.Stopwatch]::GetTimestamp(), [long]0, [long]0)
$null = $bridge.GetMethod('InitializeLegacy',$flags).Invoke($null,$arguments)
$after = @(Get-PSReadLineKeyHandler)
if ($after.Count -gt $before.Count + 3) { throw 'Manual mode registered more than three shortcuts' }
if (($after | Where-Object Key -eq Spacebar).Function -ne 'ForwardChar') { throw 'Manual mode changed Spacebar' }
if (($after | Where-Object Key -eq Backspace).Function -ne 'CustomAction') { throw 'Manual mode changed custom binding' }
$bridge.GetField('connected',$flags).SetValue($null,$true)
$bridge.GetField('negotiated',$flags).SetValue($null,$true)
if (-not $bridge::ServiceAvailable -or $bridge::AutomaticMenu) { throw 'Service availability and automatic mode are coupled' }
$bridge.GetField('connected',$flags).SetValue($null,$false)
# Fault injection at the wire boundary: a late frame must not replace a newer
# candidate, and workbench/control responses must survive ordinary coalescing.
function New-Frame([long]$Revision,[long]$Id,[string]$Kind='frame',[string]$Interaction='completion') {
    $frame=[Collections.Generic.Dictionary[string,object]]::new()
    $frame['revision']=$Revision; $frame['frame_id']=$Id
    $frame['kind']=$Kind; $frame['interaction']=$Interaction
    return $frame
}
$queue=$bridge.GetMethod('QueueIncomingFrame',$flags)
$newer=New-Frame 8 12
if (-not $queue.Invoke($null,@($newer,[long]1))) { throw 'Newest frame rejected' }
foreach ($stale in @((New-Frame 8 11),(New-Frame 7 99),(New-Frame 8 12))) {
    if ($queue.Invoke($null,@($stale,[long]2))) { throw 'Stale, duplicate or reordered frame accepted' }
}
$form=New-Frame 9 13 'frame' 'form'
$edit=New-Frame 9 13 'edit' 'form'
$null=$queue.Invoke($null,@($form,[long]3))
$null=$queue.Invoke($null,@($edit,[long]4))
$null=$queue.Invoke($null,@((New-Frame 10 14),[long]5))
$reliable=$bridge.GetField('reliableFrames',$flags).GetValue($null)
if ($reliable.Count -ne 2 -or $reliable.Dequeue()['interaction'] -ne 'form' -or $reliable.Dequeue()['kind'] -ne 'edit') { throw 'Workbench/control order lost to menu coalescing' }
if ($bridge.GetField('pending',$flags).GetValue($null)['frame_id'] -ne 14) { throw 'Newest ordinary frame missing' }
# A matching buffer/revision alone does not authorize a replacement.
$authorized=$bridge.GetMethod('EditAuthorized',$flags)
$bridge.GetField('revision',$flags).SetValue($null,[long]9)
$edit['candidate_id']='shown'
if ($authorized.Invoke($null,(,$edit))) { throw 'Unsolicited replacement authorized' }
$shown=New-Frame 9 13; $shown['candidate_id']='shown'
$bridge.GetField('acceptingFrame',$flags).SetValue($null,$shown)
if (-not $authorized.Invoke($null,(,$edit))) { throw 'Displayed candidate acceptance rejected' }
$edit['candidate_id']='wrong'
if ($authorized.Invoke($null,(,$edit))) { throw 'Wrong candidate authorized' }
$bridge.GetField('acceptingFrame',$flags).SetValue($null,$null)
$bridge.GetField('expectedUiEditRevision',$flags).SetValue($null,[long]9)
if ($authorized.Invoke($null,(,$edit))) { throw 'Candidate edit confused with form confirmation' }
$null=$edit.Remove('frame_id')
if (-not $authorized.Invoke($null,(,$edit))) { throw 'Pending form edit rejected' }
$edit['revision']=[long]8
if ($authorized.Invoke($null,(,$edit))) { throw 'Old form revision authorized' }

# Reading the separate state type must not initialize the editor on our
# behalf. The desktop CLR can run the initializer during PrepareMethod.
Add-Type -TypeDefinition @'
public static class EditorInitState {
    public static int ThreadId;
}
public class TestPrivateEditor {
    static TestPrivateEditor() {
        EditorInitState.ThreadId = System.Threading.Thread.CurrentThread.ManagedThreadId;
    }
    public static int EditorIntegrationVersion { get { return 1; } }
    public static void ReadLine() { }
    public void Initialize() { }
}
'@
$ownerThread = [Threading.Thread]::CurrentThread.ManagedThreadId
[Blueberry.Direct.Bridge]::PrepareEditor([TestPrivateEditor])
if ([Environment]::Version.Major -eq 4 -and [EditorInitState]::ThreadId -ne $ownerThread) {
    throw 'Desktop CLR must initialize the editor on the shell thread before background compilation'
}
$null = [TestPrivateEditor]::EditorIntegrationVersion
if ([EditorInitState]::ThreadId -ne $ownerThread) { throw 'Editor initialized outside the shell thread' }
Write-Output 'Compiled direct bridge codec: passed'
