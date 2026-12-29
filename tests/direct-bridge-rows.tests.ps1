param([Parameter(Mandatory=$true)][string]$AssemblyPath)
$ErrorActionPreference = 'Stop'
$null = [Reflection.Assembly]::LoadFrom($AssemblyPath)
$bridge = [Blueberry.Direct.Bridge]
$flags = [Reflection.BindingFlags]'NonPublic,Static'
$owned = $bridge.GetField('ownedRows',$flags).GetValue($null)
$bridge.GetField('paintedMenuTop',$flags).SetValue($null,2)
$owned.Add('first')
$owned.Add('second')
$owned.Add('last')

# Use the actual console buffer. One menu row was replaced by external
# output, and a line outside the menu happens to equal a candidate.
[Console]::Clear()
$lines = @('prompt','log','first','other','last','second')
for ($i=0; $i -lt $lines.Length; $i++) {
    [Console]::SetCursorPosition(0,$i)
    [Console]::Write($lines[$i])
}
$snapshot = [object[]]@($null)
if (-not $bridge.GetMethod('ReadViewport',$flags).Invoke($null,$snapshot)) { throw 'viewport missing' }
$text = [Text.StringBuilder]::new()
$bridge.GetMethod('AppendOwnedRows',$flags).Invoke($null,@($text,$snapshot[0],$false))
$expected = '{0}[3;1H{0}[0m{0}[2K{0}[5;1H{0}[0m{0}[2K' -f [char]27
if ($text.ToString() -cne $expected) { throw "Unexpected erase sequence $text" }
# Reuse at the same dimensions. A one-cell difference in case or length
# must protect the new output. Whitespace padding is still insignificant.
$spare = $bridge.GetField('spareCells',$flags)
$cells = $spare.GetValue($null)
if (!$cells -or $cells.Length -gt 8192) { throw 'Missing or oversized console scratch buffer' }
foreach ($i in @(2,3,4)) {
    [Console]::SetCursorPosition(0,$i)
    [Console]::Write(@('First','second   ','last!')[$i-2])
}
$null = $text.Clear()
$bridge.GetMethod('AppendOwnedRows',$flags).Invoke($null,@($text,$snapshot[0],$false))
$expected = '{0}[4;1H{0}[0m{0}[2K' -f [char]27
if ($text.ToString() -cne $expected) { throw "Overlapping external output erased $text" }
if (![object]::ReferenceEquals($cells,$spare.GetValue($null))) { throw 'Scratch buffer not reused' }
$character = $cells.GetType().GetElementType().GetField('Character')
foreach ($cell in $cells) {
    if ($character.GetValue($cell) -ne [char]0) { throw 'Scratch buffer retained console text' }
}

# Count editor measurements using the real viewport. Only the dispatch
# that just cleared a menu with enough space may reuse that measurement.
$boundsReads = [int[]]@(0)
$bounds = [Func[int[]]]{
    $boundsReads[0]++
    return ,([int[]]@(0,0,0,0))
}
$bridge.GetField('editorBufferBounds',$flags).SetValue($null,$bounds)
$bridge.GetField('paintedWidth',$flags).SetValue($null,[Console]::WindowWidth)
$bridge.GetField('paintedRows',$flags).SetValue($null,[Console]::WindowHeight)
$bridge.GetField('paintedLayout',$flags).SetValue($null,$true)
$cache = $bridge.GetField('keyLayout',$flags)
$clear = $bridge.GetMethod('Clear',$flags)
$owned.Clear()
$owned.Add('missing')
[Console]::SetCursorPosition(0,0)
$clear.Invoke($null,@($false,$true))
$layout = $cache.GetValue($null)
if ($null -eq $layout -or $boundsReads[0] -ne 1) { throw 'No measured menu layout' }
$request = [Collections.Generic.Dictionary[string,object]]::new()
$bridge.GetMethod('AddGeometry',$flags).Invoke($null,@($request,$layout))
if ($boundsReads[0] -ne 1 -or $request['available_rows'] -lt 12) { throw 'Remeasured immediately' }
# Even an unhandled key must consume the saved layout.
$null = $bridge.GetMethod('EditorKey',$flags).Invoke($null,@($null,$null,$false))
if ($null -ne $cache.GetValue($null)) { throw 'Layout leaked past dispatch' }
if (!$bridge.GetMethod('PrepareFrame',$flags).Invoke($null,$snapshot) -or $boundsReads[0] -ne 2) {
    throw 'Frame did not recheck editor bounds'
}
$owned.Add('missing')
$clear.Invoke($null,@($false,$false))
if ($null -ne $cache.GetValue($null)) { throw 'Ordinary clear supplied a key layout' }
[Console]::SetCursorPosition(0,[Console]::WindowHeight - 12)
$owned.Add('missing')
$clear.Invoke($null,@($false,$true))
if ($boundsReads[0] -ne 4 -or $null -ne $cache.GetValue($null)) { throw 'Short viewport supplied a key layout' }
[Console]::WriteLine('BB_ROWS_OK')
