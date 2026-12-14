#!/usr/bin/env pwsh
# 量 GPUI 探针窗口的首帧耗时：连续跑 N 次 --measure，打印每次的 first_frame_ms 与中位数。
# 口径与 Iced 线的 scripts/measure-first-frame.ps1 一致：进程启动（main() 第一条语句）到第二帧回调。
# 用法：pwsh -File strokeflow-settings-gpui-probe/scripts/measure-first-frame.ps1 [-Count 5] [-Exe <path>] [-Config <path>]
# 每次会真的开一次探针窗口（focus:false，不抢焦点），用完立刻关掉；不注入任何鼠标键盘输入。

param(
    [int]$Count = 5,
    [string]$Exe,
    [string]$Config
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
    $Config = Join-Path ([System.IO.Path]::GetTempPath()) 'strokeflow-gpui-probe-measure.toml'
    $real = Join-Path $env:APPDATA 'strokeflow\config.toml'
    if (Test-Path $real) { Copy-Item $real $Config -Force } else { throw "找不到真实配置 $real" }
}

Write-Host "可执行文件：$Exe"
Write-Host "配置副本：$Config"
Write-Host "轮数：$Count（每次都会闪一个探针窗口，focus:false）"
Write-Host ''

$values = @()
for ($i = 1; $i -le $Count; $i++) {
    $stderrFile = Join-Path ([System.IO.Path]::GetTempPath()) "strokeflow-gpui-probe-measure-$i.err"
    Remove-Item $stderrFile -ErrorAction SilentlyContinue
    $stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $Exe -ArgumentList @('--measure', '--config', $Config) -Wait -PassThru -RedirectStandardError $stderrFile
    $stopwatch.Stop()
    $raw = if (Test-Path $stderrFile) { [System.IO.File]::ReadAllText($stderrFile) } else { '' }
    $match = [regex]::Match(($raw -split "`r?`n" | Where-Object { $_ -match 'first_frame_ms=' } | Select-Object -Last 1), 'first_frame_ms=([0-9.]+)')
    if ($match.Success) {
        $ms = [double]$match.Groups[1].Value
        $values += $ms
        Write-Host ("第 {0} 次：first_frame_ms={1:N1}（进程总耗时 {2} ms，退出码 {3}）" -f $i, $ms, $stopwatch.ElapsedMilliseconds, $process.ExitCode)
    } else {
        Write-Host ("第 {0} 次：没拿到 first_frame_ms（进程总耗时 {1} ms，退出码 {2}）" -f $i, $stopwatch.ElapsedMilliseconds, $process.ExitCode)
        if ($raw) { Write-Host $raw }
    }
}

if ($values.Count -eq 0) { Write-Host '没有一次拿到数字；不要把这轮当数据。'; exit 1 }
$sorted = $values | Sort-Object
$median = if ($sorted.Count % 2 -eq 1) { $sorted[[int]($sorted.Count / 2)] } else { ($sorted[$sorted.Count / 2 - 1] + $sorted[$sorted.Count / 2]) / 2 }
Write-Host ''
Write-Host ("样本 {0} 个：min={1:N1} p50(中位数)={2:N1} max={3:N1}" -f $values.Count, $sorted[0], $median, $sorted[-1])
Write-Host '口径：进程启动（main() 里的 Instant::now()）到第二帧回调（首帧已送上屏幕），不等于「点击到窗口可见」。'
