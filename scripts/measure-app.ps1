<#
.SYNOPSIS
    Measure the release build of Tack against the budgets in docs/performance.md: time to the
    first window, memory with no and with 10 open notes, idle CPU, and the program's size.

.DESCRIPTION
    Each run starts a throwaway portable copy (a temporary folder with tack.exe and a tack_data
    folder of generated notes), so your own notes and settings are never touched. The copy is
    stopped and deleted afterwards. Run `cargo build --release` first.

    Exits with 1 if a measurement is over its budget.

.PARAMETER Exe
    The program to measure; target\release\tack.exe by default.
#>
param([string]$Exe = (Join-Path $PSScriptRoot '..\target\release\tack.exe'))
$ErrorActionPreference = 'Stop'

# Budgets: keep in step with docs/performance.md.
$StartupBudgetMs = 1000
$BaseMemoryBudgetMB = 80
$NoteMemoryBudgetMB = 2
$IdleCpuBudgetMs = 50
$SizeBudgetMB = 8
$OpenNotes = 10

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class TackWindows {
    delegate bool EnumProc(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc callback, IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    // The number of visible top-level windows of a process.
    public static int Visible(uint processId) {
        int count = 0;
        EnumWindows((window, data) => {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            if (owner == processId && IsWindowVisible(window)) { count++; }
            return true;
        }, IntPtr.Zero);
        return count;
    }
}
'@

# A notes file (format version 3) with $Open open notes out of 20.
function New-NotesJson([int]$Open) {
    $notes = foreach ($index in 0..19) {
        $rect = if ($index -lt $Open) {
            @{ x = 40.0 + 30 * $index; y = 40.0 + 30 * $index; width = 300.0; height = 300.0 }
        } else { $null }
        [ordered]@{
            id = $index; text = "# Note $index`nSome **bold** text`n- [ ] a task"; color = 'Yellow'
            open = $index -lt $Open; always_on_top = $false; rect = $rect; modified = $null
            starred = $false; trashed = $null
        }
    }
    [ordered]@{ version = 3; next_id = 20; notes = @($notes) } | ConvertTo-Json -Depth 5
}

# Start a portable copy with $Open open notes and measure it.
function Measure-Run([int]$Open) {
    $dir = Join-Path ([IO.Path]::GetTempPath()) "tack-measure-$PID-$Open"
    New-Item -ItemType Directory -Force (Join-Path $dir 'tack_data') | Out-Null
    try {
        Copy-Item $Exe (Join-Path $dir 'tack.exe')
        Set-Content -Path (Join-Path $dir 'tack_data\notes.json') -Value (New-NotesJson $Open)
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $process = Start-Process (Join-Path $dir 'tack.exe') -PassThru
        try {
            $firstWindow = $null
            while ([TackWindows]::Visible($process.Id) -lt $Open + 1) {
                if ($null -eq $firstWindow -and [TackWindows]::Visible($process.Id) -ge 1) {
                    $firstWindow = $clock.ElapsedMilliseconds
                }
                if ($clock.ElapsedMilliseconds -gt 20000) { throw "Tack showed no windows in 20 s" }
                Start-Sleep -Milliseconds 10
            }
            if ($null -eq $firstWindow) { $firstWindow = $clock.ElapsedMilliseconds }
            # Let the windows finish their first frames, then measure at rest.
            Start-Sleep -Seconds 3
            $process.Refresh()
            $cpuBefore = $process.TotalProcessorTime
            Start-Sleep -Seconds 5
            $process.Refresh()
            [pscustomobject]@{
                StartupMs = $firstWindow
                # Task Manager's "Memory" column: private memory that is in RAM.
                MemoryMB = [math]::Round($process.PrivateMemorySize64 / 1MB, 1)
                WorkingSetMB = [math]::Round($process.WorkingSet64 / 1MB, 1)
                IdleCpuMs = [math]::Round(($process.TotalProcessorTime - $cpuBefore).TotalMilliseconds)
            }
        } finally {
            Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue
            $process.WaitForExit()
        }
    } finally {
        Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
    }
}

$results = [ordered]@{}
$failed = $false
function Test-Budget([string]$Name, [double]$Value, [double]$Budget, [string]$Unit) {
    $ok = $Value -le $Budget
    $script:failed = $script:failed -or -not $ok
    $verdict = if ($ok) { 'ok' } else { 'OVER BUDGET' }
    '{0,-34} {1,8} {2,-3} (budget {3} {2})  {4}' -f $Name, $Value, $Unit, $Budget, $verdict
}

$listOnly = Measure-Run 0
$withNotes = Measure-Run $OpenNotes
$perNote = [math]::Round(($withNotes.MemoryMB - $listOnly.MemoryMB) / $OpenNotes, 2)
$sizeMB = [math]::Round((Get-Item $Exe).Length / 1MB, 2)

Test-Budget 'Start to first window' $listOnly.StartupMs $StartupBudgetMs 'ms'
Test-Budget 'Memory, list window only' $listOnly.MemoryMB $BaseMemoryBudgetMB 'MB'
Test-Budget "Memory per open note ($OpenNotes open)" $perNote $NoteMemoryBudgetMB 'MB'
Test-Budget 'CPU while idle for 5 s' ([math]::Max($listOnly.IdleCpuMs, $withNotes.IdleCpuMs)) $IdleCpuBudgetMs 'ms'
Test-Budget 'Program size' $sizeMB $SizeBudgetMB 'MB'
"(Working set, shared driver pages included: $($listOnly.WorkingSetMB) MB list only, $($withNotes.WorkingSetMB) MB with $OpenNotes notes.)"
if ($failed) { exit 1 }
