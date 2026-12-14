#!/usr/bin/env pwsh
# 量 GPUI 探针的专用内存：探针开窗保持 hold-ms，等首帧出来后按进程组（自己 + 子进程）求和。
# 专用内存 = PrivateMemorySize64（专用字节）；同时给出工作集与专用工作集作参考。
# 用法：pwsh -File strokeflow-settings-gpui-probe/scripts/measure-memory.ps1 [-Exe <path>] [-Config <path>] [-HoldMs 6000]

param(
    [string]$Exe,
    [string]$Config,
    [int]$HoldMs = 6000
)

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'requires PowerShell 7 (pwsh)' }
$probeRoot = Split-Path -Parent $PSScriptRoot
if (-not $Exe) {
    foreach ($candidate in @("$probeRoot\target\release\strokeflow-gpui-probe.exe", "$probeRoot\target\debug\strokeflow-gpui-probe.exe")) {
        if (Test-Path $candidate) { $Exe = $candidate; break }
    }
    if (-not $Exe) { throw '找不到 strokeflow-gpui-probe.exe，先在探针目录跑 cargo build --release' }
}
if (-not (Test-Path $Exe)) { throw "找不到可执行文件：$Exe" }
if (-not $Config) {
    $Config = Join-Path ([System.IO.Path]::GetTempPath()) 'strokeflow-gpui-probe-memory.toml'
    $real = Join-Path $env:APPDATA 'strokeflow\config.toml'
    if (Test-Path $real) { Copy-Item $real $Config -Force } else { throw "找不到真实配置 $real" }
}

$stderrFile = Join-Path ([System.IO.Path]::GetTempPath()) 'strokeflow-gpui-probe-memory.err'
Remove-Item $stderrFile -ErrorAction SilentlyContinue
$process = Start-Process -FilePath $Exe -ArgumentList @('--hold-ms', "$HoldMs", '--config', $Config) -PassThru -RedirectStandardError $stderrFile

# 等探针窗口出现（首帧已呈现）；stderr 被进程占着，不能直接读
$deadline = (Get-Date).AddSeconds(30)
$ready = $false
while ((Get-Date) -lt $deadline) {
    $p = Get-Process -Id $process.Id -ErrorAction SilentlyContinue
    if (-not $p) { break }
    if ($p.MainWindowHandle -ne [IntPtr]::Zero) { $ready = $true; break }
    Start-Sleep -Milliseconds 50
}
if (-not $ready) { Write-Host '等不到探针窗口'; try { $process.Kill() } catch {}; exit 1 }
Start-Sleep -Milliseconds 800

# 进程组：探针自己 + 它的子进程（GPUI 单进程，通常没有子进程）
$all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
$ids = [System.Collections.Generic.List[int]]::new()
$ids.Add($process.Id)
$changed = $true
while ($changed) {
    $changed = $false
    foreach ($p in $all) {
        if ($ids.Contains([int]$p.ParentProcessId) -and -not $ids.Contains([int]$p.ProcessId)) { $ids.Add([int]$p.ProcessId); $changed = $true }
    }
}

$totalPrivate = 0L; $totalWorking = 0L
foreach ($id in $ids) {
    $p = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($p) {
        Write-Host ("进程 {0} {1}：Private={2:N1} MB  WorkingSet={3:N1} MB" -f $p.Id, $p.ProcessName, ($p.PrivateMemorySize64 / 1MB), ($p.WorkingSet64 / 1MB))
        $totalPrivate += $p.PrivateMemorySize64
        $totalWorking += $p.WorkingSet64
    }
}

# 专用工作集（任务管理器那一列）取性能计数器；拿不到就只报前两项
$privateWs = $null
try {
    $name = (Get-Process -Id $process.Id).ProcessName
    $counter = Get-Counter "\Process($name)\Working Set - Private" -ErrorAction Stop
    $privateWs = ($counter.CounterSamples | Measure-Object -Property CookedValue -Sum).Sum
} catch { $privateWs = $null }

Write-Host ''
Write-Host ("进程组 {0} 个进程：专用内存（PrivateMemorySize64）={1:N1} MB，工作集={2:N1} MB" -f $ids.Count, ($totalPrivate / 1MB), ($totalWorking / 1MB))
if ($null -ne $privateWs) { Write-Host ("专用工作集（Working Set - Private）={0:N1} MB" -f ($privateWs / 1MB)) } else { Write-Host '专用工作集：本机计数器没取到，未报告' }

try { $process.WaitForExit(15000) | Out-Null } catch {}
