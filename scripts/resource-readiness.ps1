# Win32_Process retains the original parent's PID after that process exits.
# A later process can reuse it. Check every edge, including grandchildren.
function Get-ResourceProcessTreeIds {
    param([int]$RootProcessId, [object[]]$Processes)
    $ids=[Collections.Generic.HashSet[int]]::new()
    $null=$ids.Add($RootProcessId)
    $created=@{}
    foreach ($item in $Processes) { $created[[int]$item.ProcessId]=$item.CreationDate }
    do {
        $changed=$false
        foreach ($item in $Processes) {
            $parent=[int]$item.ParentProcessId
            if (-not $ids.Contains($parent)) { continue }
            # Equal or missing timestamps cannot prove PID reuse. Retain
            # these processes and the sampler's full identity checks.
            if ($null -ne $created[$parent] -and $null -ne $item.CreationDate -and
                $item.CreationDate -lt $created[$parent]) { continue }
            if ($ids.Add([int]$item.ProcessId)) { $changed=$true }
        }
    } while ($changed)
    return ,$ids
}

# The historical Direct adapters publish count only after the helper exits.
# A stable PID list alone can include that still-running initialization helper.
function Get-ResourceReadiness {
    param([string]$Directory)
    if (-not $Directory) { return @{ready=$true; required=$false} }
    $result=@{ready=$false; required=$true; reason='adapter_not_published'}
    try {
        $files=@(Get-ChildItem -LiteralPath $Directory -Filter adapter.json -Recurse -File -ErrorAction Stop)
        if ($files.Count -ne 1) { return $result }
        $adapter=Get-Content -LiteralPath $files[0].FullName -Raw -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop
        $result.path=$files[0].FullName
        $result.system_count=$adapter.system_commands.count
        $result.system_error=$adapter.system_commands.error
        $result.session_complete=$adapter.session_commands.complete
        $result.reason='metadata_initializing'
        if ($adapter.system_commands.error -or $adapter.session_commands.error) {
            $result.reason='metadata_failed'
        } elseif ($adapter.host_mode -eq 'direct' -and $adapter.session_commands.complete -eq $true -and $adapter.system_commands.count -gt 0) {
            $result.ready=$true
            $result.reason='metadata_published'
        }
    } catch { $result.reason='adapter_unreadable'; $result.error=$_.Exception.Message }
    return $result
}
