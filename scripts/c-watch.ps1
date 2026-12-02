<#
.SYNOPSIS
  C: watch for Forge (Windows). Proves nothing was written to C: by listing and diffing the usual places.

.DESCRIPTION
  c-watch.ps1 snapshot <label>   write <Root>\.tmp\c-watch\<label>.tsv
  c-watch.ps1 diff <a> <b>       write <Root>\.tmp\c-watch\diff-<a>-<b>.txt ; exit 1 if any NEW/CHANGED row is unexplained
  c-watch.ps1 -Help              this text

  TSV columns: root, relative path, kind (d/f/v), size, LastWriteTimeUtc (ISO-8601).
  Registry rows (root "HKCU\Environment", kind v): size = value length, last column = fingerprint
  "len=N first40..last40" (no hashing; values whose name looks secret get "len=N" only).
  Lines starting with # are comments; the footer comment row counts skipped (access-denied) entries.

  Roots come from [Environment]::GetFolderPath of the real user profile, not from $env:TEMP.
  Noise file: scripts\c-watch-noise.txt   (pattern<TAB>reason<TAB>owner[<TAB>mode])
    mode: all (default)  explains NEW, REMOVED and CHANGED rows
          changed-only   explains CHANGED rows only (a NEW row still fails)
          present-only   never explains NEW/CHANGED; documents entries that already existed
  Patterns are -like globs on <root>\<relative path>, with %VAR% expanded at diff time
  (%LocalAppData%, %AppData%, %UserProfile%, %ProgramData%). Patterns starting with ~/ are macOS-only.
#>
[CmdletBinding()]
param(
    [Parameter(Position = 0)][string]$Command,
    [Parameter(Position = 1)][string]$A,
    [Parameter(Position = 2)][string]$B,
    [string]$Root = 'G:\Forge',
    [switch]$Help
)

$ErrorActionPreference = 'Stop'

function Show-Usage {
    Get-Help -Full $PSCommandPath | Out-String -Width 120 | Write-Host
}

if ($Help -or [string]::IsNullOrEmpty($Command)) {
    Show-Usage
    if ($Help) { exit 0 } else { exit 2 }
}

$OutDir = Join-Path $Root '.tmp\c-watch'
$NoiseFile = Join-Path $PSScriptRoot 'c-watch-noise.txt'
$Inv = [System.Globalization.CultureInfo]::InvariantCulture
$Utf8 = New-Object System.Text.UTF8Encoding($false)

function Test-Label([string]$Label) {
    if ($Label -notmatch '^[A-Za-z0-9._-]+$') {
        Write-Error "Invalid label '$Label' (use letters, digits, . _ -)"
    }
}

function Get-Roots {
    $r = @{
        LocalAppData = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
        AppData      = [Environment]::GetFolderPath([Environment+SpecialFolder]::ApplicationData)
        UserProfile  = [Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile)
        ProgramData  = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)
    }
    return $r
}

function Format-Utc([DateTime]$t) {
    return $t.ToUniversalTime().ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", $Inv)
}

# Lists children of $RootPath down to $MaxDepth levels; never follows reparse points.
function Add-Tree([string]$RootPath, [int]$MaxDepth, $Rows, $State) {
    if (-not [System.IO.Directory]::Exists($RootPath)) { return }
    $queue = New-Object System.Collections.Generic.Queue[object]
    $queue.Enqueue(@((New-Object System.IO.DirectoryInfo($RootPath)), '', 1))
    while ($queue.Count -gt 0) {
        $item = $queue.Dequeue()
        $dir = $item[0]; $prefix = $item[1]; $depth = $item[2]
        try {
            $children = $dir.GetFileSystemInfos()
        } catch {
            $State.Denied++
            continue
        }
        foreach ($c in $children) {
            try {
                $rel = if ($prefix -eq '') { $c.Name } else { $prefix + '\' + $c.Name }
                $isDir = ($c.Attributes -band [System.IO.FileAttributes]::Directory) -ne 0
                $size = if ($isDir) { 0 } else { $c.Length }
                $kind = if ($isDir) { 'd' } else { 'f' }
                $Rows.Add(($RootPath, $rel, $kind, $size, (Format-Utc $c.LastWriteTimeUtc) -join "`t"))
                $isLink = ($c.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0
                if ($isDir -and -not $isLink -and $depth -lt $MaxDepth) {
                    $queue.Enqueue(@($c, $rel, ($depth + 1)))
                }
            } catch {
                $State.Denied++
            }
        }
    }
}

function Add-EnvRegistry($Rows, $State) {
    try {
        $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
        if ($null -eq $key) { return }
        foreach ($n in $key.GetValueNames()) {
            $v = $key.GetValue($n, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            $s = if ($v -is [string[]]) { $v -join ';' } else { [string]$v }
            $len = $s.Length
            if ($n -match '(?i)key|token|secret|passw|credential') {
                $fp = "len=$len"
            } else {
                $s1 = $s -replace '[\t\r\n]', ' '
                $first = $s1.Substring(0, [Math]::Min(40, $s1.Length))
                $last = if ($s1.Length -gt 40) { $s1.Substring([Math]::Max(40, $s1.Length - 40)) } else { '' }
                $fp = "len=$len $first..$last"
            }
            $Rows.Add((@('HKCU\Environment', $n, 'v', $len, $fp) -join "`t"))
        }
        $key.Close()
    } catch {
        $State.Denied++
    }
}

function Invoke-Snapshot([string]$Label) {
    Test-Label $Label
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $roots = Get-Roots
    $rows = New-Object System.Collections.Generic.List[string]
    $state = @{ Denied = 0 }

    foreach ($k in 'LocalAppData', 'AppData', 'UserProfile', 'ProgramData') {
        Add-Tree $roots[$k] 1 $rows $state
    }
    $hot = @(
        (Join-Path $roots.UserProfile '.cargo'),
        (Join-Path $roots.UserProfile '.rustup'),
        (Join-Path $roots.LocalAppData 'Temp'),
        (Join-Path $roots.LocalAppData 'D3DSCache'),
        (Join-Path $roots.LocalAppData 'NVIDIA'),
        'G:\rust'
    )
    foreach ($h in $hot) { Add-Tree $h 2 $rows $state }
    Add-EnvRegistry $rows $state

    $rows.Add("# denied=$($state.Denied) rows=$($rows.Count) taken=$(Format-Utc (Get-Date))")
    [void][System.IO.Directory]::CreateDirectory($OutDir)
    $path = Join-Path $OutDir "$Label.tsv"
    [System.IO.File]::WriteAllLines($path, $rows, $Utf8)
    $sw.Stop()
    Write-Host ("snapshot '{0}': {1} rows, {2} access-denied skipped, {3:N1}s -> {4}" -f $Label, ($rows.Count - 1), $state.Denied, $sw.Elapsed.TotalSeconds, $path)
    exit 0
}

function Read-Snapshot([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { Write-Error "Snapshot not found: $Path" }
    $map = @{}
    foreach ($line in [System.IO.File]::ReadAllLines($Path, $Utf8)) {
        if ($line.StartsWith('#') -or $line.Length -eq 0) { continue }
        $f = $line.Split("`t")
        if ($f.Count -lt 5) { continue }
        $map[$f[0] + "`t" + $f[1]] = [pscustomobject]@{ Root = $f[0]; Rel = $f[1]; Kind = $f[2]; Size = $f[3]; Time = $f[4] }
    }
    return $map
}

function Read-Noise($Roots) {
    $list = New-Object System.Collections.Generic.List[object]
    if (-not (Test-Path -LiteralPath $NoiseFile)) { return $list }
    $n = 0
    foreach ($line in [System.IO.File]::ReadAllLines($NoiseFile, $Utf8)) {
        $n++
        if ($line.Trim().Length -eq 0 -or $line.TrimStart().StartsWith('#')) { continue }
        $f = $line.Split("`t")
        if ($f.Count -lt 3) { Write-Warning "noise file line ${n}: need pattern<TAB>reason<TAB>owner"; continue }
        $mode = if ($f.Count -ge 4 -and $f[3].Trim() -ne '') { $f[3].Trim().ToLowerInvariant() } else { 'all' }
        if ($mode -notin 'all', 'changed-only', 'present-only') { Write-Warning "noise file line ${n}: unknown mode '$mode'"; continue }
        if ($f[0].StartsWith('~/')) { continue }   # macOS-only
        $pat = [regex]::Replace($f[0], '%(\w+)%', {
                param($m)
                $name = $m.Groups[1].Value
                foreach ($k in $Roots.Keys) {
                    if ($k -ieq $name) { return [System.Management.Automation.WildcardPattern]::Escape($Roots[$k]) }
                }
                return $m.Value
            })
        if ($pat -match '%\w+%') { Write-Warning "noise file line ${n}: unknown variable in '$($f[0])'"; continue }
        $list.Add([pscustomobject]@{ Pattern = $pat; Raw = $f[0]; Reason = $f[1]; Owner = $f[2]; Mode = $mode })
    }
    return $list
}

function Find-Noise($Noise, [string]$Full, [string]$Type) {
    foreach ($e in $Noise) {
        if ($Full -notlike $e.Pattern) { continue }
        if ($e.Mode -eq 'present-only') { continue }
        if ($e.Mode -eq 'changed-only' -and $Type -ne 'CHANGED') { continue }
        return $e
    }
    return $null
}

function Invoke-Diff([string]$From, [string]$To) {
    Test-Label $From; Test-Label $To
    $roots = Get-Roots
    $a = Read-Snapshot (Join-Path $OutDir "$From.tsv")
    $b = Read-Snapshot (Join-Path $OutDir "$To.tsv")
    $noise = Read-Noise $roots

    $new = @(); $removed = @(); $changed = @(); $explained = @()
    $presentOnly = 0
    foreach ($k in $b.Keys) {
        $r = $b[$k]
        $full = if ($r.Root.StartsWith('HKCU')) { $r.Root + '\' + $r.Rel } else { Join-Path $r.Root $r.Rel }
        if (-not $a.ContainsKey($k)) {
            $line = "$full`t$($r.Kind)`t$($r.Size)`t$($r.Time)"
            $e = Find-Noise $noise $full 'NEW'
            if ($e) { $explained += "NEW`t$line`t$($e.Reason) [$($e.Owner)]" } else { $new += $line }
        } else {
            $o = $a[$k]
            if ($o.Size -ne $r.Size -or $o.Time -ne $r.Time -or $o.Kind -ne $r.Kind) {
                $line = "$full`t$($r.Kind)`tsize $($o.Size) -> $($r.Size)`tmtime $($o.Time) -> $($r.Time)"
                $e = Find-Noise $noise $full 'CHANGED'
                if ($e) { $explained += "CHANGED`t$line`t$($e.Reason) [$($e.Owner)]" } else { $changed += $line }
            } else {
                foreach ($e in $noise) { if ($e.Mode -eq 'present-only' -and $full -like $e.Pattern) { $presentOnly++; break } }
            }
        }
    }
    foreach ($k in $a.Keys) {
        if (-not $b.ContainsKey($k)) {
            $r = $a[$k]
            $full = if ($r.Root.StartsWith('HKCU')) { $r.Root + '\' + $r.Rel } else { Join-Path $r.Root $r.Rel }
            $line = "$full`t$($r.Kind)`t$($r.Size)`t$($r.Time)"
            $e = Find-Noise $noise $full 'REMOVED'
            if ($e) { $explained += "REMOVED`t$line`t$($e.Reason) [$($e.Owner)]" } else { $removed += $line }
        }
    }

    $out = New-Object System.Collections.Generic.List[string]
    $out.Add("c-watch diff $From -> $To")
    $out.Add('')
    $out.Add("== NEW ($($new.Count)) ==");         $new | Sort-Object | ForEach-Object { $out.Add($_) }
    $out.Add('')
    $out.Add("== REMOVED ($($removed.Count)) ==");  $removed | Sort-Object | ForEach-Object { $out.Add($_) }
    $out.Add('')
    $out.Add("== CHANGED ($($changed.Count)) ==");  $changed | Sort-Object | ForEach-Object { $out.Add($_) }
    $out.Add('')
    $out.Add("== EXPLAINED (noise) ($($explained.Count)) ==");  $explained | Sort-Object | ForEach-Object { $out.Add($_) }
    $out.Add('')
    $out.Add("(present-only matches, unchanged in both snapshots: $presentOnly)")

    [void][System.IO.Directory]::CreateDirectory($OutDir)
    $path = Join-Path $OutDir "diff-$From-$To.txt"
    [System.IO.File]::WriteAllLines($path, $out, $Utf8)
    $bad = $new.Count + $changed.Count
    Write-Host ("diff {0} -> {1}: NEW {2}, REMOVED {3}, CHANGED {4}, EXPLAINED {5} ({6}) -> {7}" -f $From, $To, $new.Count, $removed.Count, $changed.Count, $explained.Count, $(if ($bad -gt 0) { 'UNEXPLAINED NEW/CHANGED' } else { 'clean' }), $path)
    if ($bad -gt 0) { exit 1 } else { exit 0 }
}

switch ($Command.ToLowerInvariant()) {
    'snapshot' {
        if (-not $A) { Show-Usage; exit 2 }
        Invoke-Snapshot $A
    }
    'diff' {
        if (-not $A -or -not $B) { Show-Usage; exit 2 }
        Invoke-Diff $A $B
    }
    default { Show-Usage; exit 2 }
}
