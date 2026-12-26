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
[Console]::WriteLine('BB_ROWS_OK')
