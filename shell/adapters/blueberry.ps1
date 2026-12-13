# Session-scoped native completers. The dedicated Windows editor is launched with blueberry run.
$blueberryNative = {
    param($wordToComplete, $commandAst, $cursorPosition)
    $bin = if ($env:BLUEBERRY_BIN) { $env:BLUEBERRY_BIN } else { 'blueberry' }
    $buffer = $commandAst.Extent.Text
    $end = [Math]::Min($buffer.Length, [Math]::Max(0, $cursorPosition - $commandAst.Extent.StartOffset))
    $buffer = $buffer.Substring(0,$end)
    if ($cursorPosition -gt $commandAst.Extent.EndOffset) { $buffer += ' ' }
    $OutputEncoding = [Text.UTF8Encoding]::new($false)
    $buffer | & $bin complete --shell pwsh --stdin --words | ForEach-Object {
        if ($_) { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }
    }
}
Register-ArgumentCompleter -Native -CommandName ('@ROOTS@' -split ' ') -ScriptBlock $blueberryNative
