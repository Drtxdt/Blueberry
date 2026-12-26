# Regenerate a bundled signature table in a clean -NoProfile process.
# Do not run on editor startup. Only the stock PowerShell modules are read.
[CmdletBinding()]
param([Parameter(Mandatory)][string] $OutputFile)

$ErrorActionPreference = 'Stop'
$savedModulePath = $env:PSModulePath
try {
    $env:PSModulePath = [IO.Path]::Combine($PSHOME, 'Modules')
    $modules = @('Microsoft.PowerShell.Core')
    foreach ($module in 'Management','Utility','Host','Security','Diagnostics','Archive') {
        $name = 'Microsoft.PowerShell.' + $module
        if ([IO.Directory]::Exists([IO.Path]::Combine($env:PSModulePath, $name))) {
            Import-Module -Name $name -Scope Local -ErrorAction Stop
            $modules += $name
        }
    }
    $PSModuleAutoLoadingPreference = 'None'
    $common = @('Verbose','Debug','ErrorAction','WarningAction','InformationAction',
                'ErrorVariable','WarningVariable','InformationVariable','OutVariable',
                'OutBuffer','PipelineVariable')
    if ($PSVersionTable.PSVersion -ge [version]'7.4') { $common += 'ProgressAction' }

    $lines = [Collections.Generic.List[string]]::new()
    $commands = Get-Command -ListImported -Module $modules -CommandType Cmdlet,Function
    # Desktop ships Get-Verb as a session function with no module name.
    if ($PSVersionTable.PSEdition -eq 'Desktop') {
        $commands += Get-Command -ListImported -CommandType Function -Name Get-Verb
    }
    $records = @{}
    foreach ($command in $commands) {
        if ($command.Name -notmatch '^[a-z]+-[a-z0-9]+$') { continue }
        $sets = @($command.ParameterSets)
        if ($sets.Count -gt 32) { throw "Too many parameter sets for $($command.Name)" }
        $types = @{}
        $masks = @{}
        $aliases = @{}
        for ($n = 0; $n -lt $sets.Count; $n++) {
            foreach ($item in $sets[$n].Parameters) {
                if ($item.IsDynamic -or $item.Name -notmatch '^[a-z][a-z0-9_]*$') { continue }
                $key = $item.Name
                $type = $item.ParameterType
                $inner = [Nullable]::GetUnderlyingType($type)
                if ($null -ne $inner) { $type = $inner }
                $types[$key] = ($type.Name -replace '\x60[0-9]+','')
                $masks[$key] = [long]$masks[$key] -bor ([long]1 -shl $n)
                $names = [string[]]@($item.Aliases | Where-Object { $_ -match '^[a-z][a-z0-9_]*$' })
                [Array]::Sort($names, [StringComparer]::OrdinalIgnoreCase)
                $aliases[$key] = $names -join ','
            }
        }
        $all = ([long]1 -shl $sets.Count) - 1
        $hasCommon = $true
        foreach ($key in $common) {
            if ($masks[$key] -ne $all) { $hasCommon = $false; break }
        }
        $parts = [Collections.Generic.List[string]]::new()
        $keys = [string[]]@($types.Keys)
        [Array]::Sort($keys, [StringComparer]::OrdinalIgnoreCase)
        foreach ($key in $keys) {
            if ($hasCommon -and $key -in $common) { continue }
            $display = [char]::ToUpperInvariant($key[0]).ToString() + $key.Substring(1)
            $field = $display + ':' + $types[$key]
            if ($masks[$key] -ne $all -or $aliases[$key]) {
                $field += ':'
                if ($masks[$key] -ne $all) { $field += $masks[$key].ToString('x') }
                if ($aliases[$key]) { $field += ':' + $aliases[$key] }
            }
            $parts.Add($field)
        }
        if ($hasCommon) { $parts.Add('*') }
        if ($parts.Count -gt 0) {
            $records[$command.Name] = $command.Name + "`t" + $command.CommandType.ToString() + "`t" + ($parts -join ' ')
        }
    }
    $names = [string[]]@($records.Keys)
    [Array]::Sort($names, [StringComparer]::OrdinalIgnoreCase)
    $platform = if ([IO.Path]::DirectorySeparatorChar -eq '\') { 'Windows' } else { 'Unix' }
    $lines.Add("# PowerShell $($PSVersionTable.PSVersion) $platform")
    $lines.Add("# Command, kind, parameters. Name:Type[:set-mask[:aliases]]. * adds common parameters.")
    foreach ($name in $names) { $lines.Add($records[$name]) }
    if ($lines.Count -lt 150) { throw 'Incomplete PowerShell metadata' }
    [IO.File]::WriteAllText($OutputFile, ($lines -join "`n") + "`n", [Text.UTF8Encoding]::new($false))
} finally {
    $env:PSModulePath = $savedModulePath
}
