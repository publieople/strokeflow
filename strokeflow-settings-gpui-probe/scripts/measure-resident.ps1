#!/usr/bin/env pwsh
# 常驻持窗验证：进程启动时就绪（GPU 已初始化），再用本机回环 TCP 命令开/关/隐/显探针窗口。
# 起止点：
#   * resident_ready_ms：进程入口 main() -> application().run 回调开始（GPU 已初始化完）
#   * opened_proxy_ms / shown_proxy_ms：GPUI 主线程收到命令 -> 第二帧回调（首帧已呈现；rendered_rows 是那一帧画的行数）
#   * script_send_to_reply_ms：脚本发出命令 -> 收到回复（含 IPC 与轮询，是代理指标，不是真实点击）
# 不注入输入、不抢焦点（窗口 focus:false / SW_SHOWNOACTIVATE）、不碰真实配置（只读副本）。
# 用法：pwsh -File strokeflow-settings-gpui-probe/scripts/measure-resident.ps1 [-ColdRuns 5] [-Cycles 10] [-Screenshot path]

param(
    [string]$Exe,
    [string]$Config,
    [int]$ColdRuns = 5,
    [int]$Cycles = 10,
    [string]$Screenshot = ""
)

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'requires PowerShell 7 (pwsh)' }
$probeRoot = Split-Path -Parent $PSScriptRoot
if (-not $Exe) {
    foreach ($c in @("$probeRoot\target\release\strokeflow-gpui-probe.exe", "$probeRoot\target\debug\strokeflow-gpui-probe.exe")) {
        if (Test-Path $c) { $Exe = $c; break }
    }
    if (-not $Exe) { throw '找不到 strokeflow-gpui-probe.exe，先在探针目录跑 cargo build --release' }
}
if (-not (Test-Path $Exe)) { throw "找不到可执行文件：$Exe" }
if (-not $Config) {
    $Config = Join-Path ([System.IO.Path]::GetTempPath()) 'strokeflow-gpui-probe-resident.toml'
    $real = Join-Path $env:APPDATA 'strokeflow\config.toml'
    if (Test-Path $real) { Copy-Item $real $Config -Force } else { throw "找不到真实配置 $real" }
}

$captureHelper = @'
using System;
using System.Runtime.InteropServices;
public static class GpuiProbeResidentCapture {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint flags);
    public const uint PW_RENDERFULLCONTENT = 2;
}
'@
Add-Type -TypeDefinition $captureHelper -Language CSharp
Add-Type -AssemblyName System.Drawing

function Save-WindowShot([int]$ProcessId, [string]$Path) {
    $p = Get-Process -Id $ProcessId -ErrorAction Stop
    $p.Refresh()
    $hwnd = $p.MainWindowHandle
    if ($hwnd -eq [IntPtr]::Zero) { Write-Host '截图跳过：拿不到窗口句柄'; return }
    $rect = New-Object GpuiProbeResidentCapture+RECT
    [GpuiProbeResidentCapture]::GetWindowRect($hwnd, [ref]$rect) | Out-Null
    $w = $rect.Right - $rect.Left; $h = $rect.Bottom - $rect.Top
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $hdc = $g.GetHdc()
    $ok = [GpuiProbeResidentCapture]::PrintWindow($hwnd, $hdc, [GpuiProbeResidentCapture]::PW_RENDERFULLCONTENT)
    $g.ReleaseHdc($hdc); $g.Dispose()
    $dir = Split-Path -Parent $Path
    if ($dir -and -not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
    $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
    Write-Host ("截图：{0} ({1}x{2}, PrintWindow={3})" -f $Path, $w, $h, $ok)
}

function Start-Resident([string]$Tag) {
    $portFile = Join-Path ([System.IO.Path]::GetTempPath()) ("strokeflow-gpui-probe-port-" + $Tag + ".txt")
    Remove-Item $portFile -ErrorAction SilentlyContinue
    $errFile = Join-Path ([System.IO.Path]::GetTempPath()) ("strokeflow-gpui-probe-res-" + $Tag + ".err")
    Remove-Item $errFile -ErrorAction SilentlyContinue
    $proc = Start-Process -FilePath $Exe -ArgumentList @('--resident', '--port-file', $portFile, '--config', $Config) -PassThru -RedirectStandardError $errFile
    $deadline = (Get-Date).AddSeconds(20)
    $port = 0
    while ((Get-Date) -lt $deadline) {
        if (Test-Path $portFile) {
            $text = Get-Content $portFile -Raw -ErrorAction SilentlyContinue
            if ($text -and $text.Trim() -match '^\d+$') { $port = [int]$text.Trim(); break }
        }
        Start-Sleep -Milliseconds 20
    }
    if (-not $port) { try { $proc.Kill() } catch {}; throw "等不到端口文件 $portFile" }
    $client = [System.Net.Sockets.TcpClient]::new()
    $client.Connect('127.0.0.1', $port)
    $stream = $client.GetStream()
    $writer = New-Object System.IO.StreamWriter($stream)
    $writer.AutoFlush = $true
    $reader = New-Object System.IO.StreamReader($stream)
    [pscustomobject]@{ Proc = $proc; Client = $client; Writer = $writer; Reader = $reader; Port = $port; ErrFile = $errFile }
}

function Send-Cmd($R, [string]$Cmd) {
    $R.Writer.WriteLine($Cmd)
    $R.Reader.ReadLine()
}

function Stop-Resident($R) {
    try { $null = Send-Cmd $R 'quit' } catch {}
    try { $null = $R.Proc.WaitForExit(5000) } catch {}
    if (-not $R.Proc.HasExited) { try { $R.Proc.Kill() } catch {} }
    try { $R.Client.Close() } catch {}
}

function Get-Mem([int]$ProcessId) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
    $ids = [System.Collections.Generic.List[int]]::new(); $ids.Add($ProcessId)
    $changed = $true
    while ($changed) {
        $changed = $false
        foreach ($p in $all) { if ($ids.Contains([int]$p.ParentProcessId) -and -not $ids.Contains([int]$p.ProcessId)) { $ids.Add([int]$p.ProcessId); $changed = $true } }
    }
    $priv = 0L; $ws = 0L; $members = @()
    foreach ($id in $ids) {
        $p = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($p) { $priv += $p.PrivateMemorySize64; $ws += $p.WorkingSet64; $members += ("{0}:{1:N1}MB" -f $p.ProcessName, ($p.PrivateMemorySize64 / 1MB)) }
    }
    $pws = $null
    try {
        $p = Get-Process -Id $ProcessId
        $c = Get-Counter ("\Process(" + $p.ProcessName + ")\Working Set - Private") -ErrorAction Stop
        $pws = [math]::Round(((($c.CounterSamples | Measure-Object -Property CookedValue -Sum).Sum) / 1MB), 1)
    } catch { $pws = $null }
    $pwsText = if ($null -ne $pws) { [string]$pws } else { 'n/a' }
    [pscustomobject]@{ PrivateMB = [math]::Round($priv / 1MB, 1); WorkingSetMB = [math]::Round($ws / 1MB, 1); PrivateWorkSet = $pwsText; Members = ($members -join ', ') }
}

function Get-Field([string]$Line, [string]$Key) {
    if (-not $Line) { return '' }
    $m = [regex]::Match($Line, ($Key + '=([^ ]+)'))
    if ($m.Success) { $m.Groups[1].Value } else { '' }
}

function Get-Median($Values) {
    $s = @($Values | Sort-Object)
    if ($s.Count -eq 0) { return 0 }
    if ($s.Count % 2 -eq 1) { return $s[[int]($s.Count / 2)] }
    return ($s[$s.Count / 2 - 1] + $s[$s.Count / 2]) / 2
}

Write-Host "可执行文件：$Exe"
Write-Host "配置副本：$Config"
Write-Host ''

Write-Host '== A. 常驻就绪后首次打开（每个样本一个全新进程，就绪后空等 1 秒再 open）=='
$cold = @()
for ($i = 1; $i -le $ColdRuns; $i++) {
    $r = Start-Resident ("cold" + $i)
    $state = Send-Cmd $r 'state'
    $readyMs = [double](Get-Field $state 'ready_ms')
    Start-Sleep -Milliseconds 1000
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $openLine = Send-Cmd $r 'open'
    $scriptMs = $sw.Elapsed.TotalMilliseconds
    $proxy = [double](Get-Field $openLine 'opened_proxy_ms')
    $cold += $proxy
    Write-Host ("第 {0} 次：resident_ready_ms={1:N1}  script_send_to_reply_ms={2:N1}  opened_proxy_ms={3:N1}  rendered_rows={4}  原始：{5}" -f $i, $readyMs, $scriptMs, $proxy, (Get-Field $openLine 'rendered_rows'), $openLine)
    Stop-Resident $r
}
Write-Host ("首次打开 opened_proxy_ms：中位数={0:N1}（min={1:N1} max={2:N1}，n={3}）" -f (Get-Median $cold), (@($cold | Sort-Object)[0]), (@($cold | Sort-Object)[-1]), $cold.Count)
Write-Host ''

Write-Host '== B. 单个常驻进程：生命周期、内存与反复开关 =='
$r = Start-Resident 'life'
$state = Send-Cmd $r 'state'
Write-Host ("resident_ready_ms=" + (Get-Field $state 'ready_ms') + "  state: $state")
Start-Sleep -Milliseconds 1000
$m = Get-Mem $r.Proc.Id
Write-Host ("内存[就绪、从未开窗、空闲1s]：专用={0} MB 工作集={1} MB 专用工作集={2} MB 进程组=[{3}]" -f $m.PrivateMB, $m.WorkingSetMB, $m.PrivateWorkSet, $m.Members)

$sw = [System.Diagnostics.Stopwatch]::StartNew()
$openLine = Send-Cmd $r 'open'
$scriptMs = $sw.Elapsed.TotalMilliseconds
Write-Host ("首次打开：{0}  script_send_to_reply_ms={1:N1}" -f $openLine, $scriptMs)
Start-Sleep -Milliseconds 1000
$m = Get-Mem $r.Proc.Id
Write-Host ("内存[打开后空闲1s]：专用={0} MB 工作集={1} MB 专用工作集={2} MB 进程组=[{3}]" -f $m.PrivateMB, $m.WorkingSetMB, $m.PrivateWorkSet, $m.Members)
if ($Screenshot) { Save-WindowShot $r.Proc.Id $Screenshot }
Write-Host ("state: " + (Send-Cmd $r 'state'))

$hide = Send-Cmd $r 'hide'
Start-Sleep -Milliseconds 1500
$m = Get-Mem $r.Proc.Id
Write-Host ("hide -> {0}；内存[隐藏后空闲1.5s]：专用={1} MB 工作集={2} MB 专用工作集={3} MB" -f $hide, $m.PrivateMB, $m.WorkingSetMB, $m.PrivateWorkSet)
Write-Host ("state: " + (Send-Cmd $r 'state'))

Write-Host '-- 隐藏后再显示 5 次 --'
$shows = @()
for ($j = 1; $j -le 5; $j++) {
    $line = Send-Cmd $r 'show'
    $v = [double](Get-Field $line 'shown_proxy_ms')
    $shows += $v
    Write-Host ("隐藏后第 {0} 次显示：shown_proxy_ms={1:N1} rendered_rows={2}" -f $j, $v, (Get-Field $line 'rendered_rows'))
    Start-Sleep -Milliseconds 250
    $null = Send-Cmd $r 'hide'
    Start-Sleep -Milliseconds 250
}
$null = Send-Cmd $r 'show'
Start-Sleep -Milliseconds 1000
$m = Get-Mem $r.Proc.Id
Write-Host ("内存[显隐循环后可见、空闲1s]：专用={0} MB 工作集={1} MB 专用工作集={2} MB" -f $m.PrivateMB, $m.WorkingSetMB, $m.PrivateWorkSet)

$close = Send-Cmd $r 'close'
Start-Sleep -Milliseconds 800
$m = Get-Mem $r.Proc.Id
Write-Host ("close -> {0}；内存[关闭后空闲0.8s]：专用={1} MB 工作集={2} MB 专用工作集={3} MB 进程组=[{4}]" -f $close, $m.PrivateMB, $m.WorkingSetMB, $m.PrivateWorkSet, $m.Members)
Write-Host ("state: " + (Send-Cmd $r 'state'))

Write-Host '-- 关闭后重新打开 5 次（每次关后量内存）--'
$reopens = @()
for ($j = 1; $j -le 5; $j++) {
    $line = Send-Cmd $r 'open'
    $v = [double](Get-Field $line 'opened_proxy_ms')
    $reopens += $v
    Write-Host ("关闭后第 {0} 次重开：opened_proxy_ms={1:N1} rendered_rows={2}" -f $j, $v, (Get-Field $line 'rendered_rows'))
    Start-Sleep -Milliseconds 250
    $null = Send-Cmd $r 'close'
    Start-Sleep -Milliseconds 500
    $m = Get-Mem $r.Proc.Id
    Write-Host ("  关闭后内存：专用={0} MB 工作集={1} MB 专用工作集={2} MB" -f $m.PrivateMB, $m.WorkingSetMB, $m.PrivateWorkSet)
}
Write-Host ("关闭后重开 opened_proxy_ms：中位数={0:N1}（min={1:N1} max={2:N1}）" -f (Get-Median $reopens), (@($reopens | Sort-Object)[0]), (@($reopens | Sort-Object)[-1]))

Write-Host ("-- 反复开关 {0} 轮（open->等150ms->close->等400ms）--" -f $Cycles)
$cycleMem = @()
for ($j = 1; $j -le $Cycles; $j++) {
    $line = Send-Cmd $r 'open'
    $v = [double](Get-Field $line 'opened_proxy_ms')
    Start-Sleep -Milliseconds 150
    $null = Send-Cmd $r 'close'
    Start-Sleep -Milliseconds 400
    $m = Get-Mem $r.Proc.Id
    $cycleMem += [double]$m.PrivateMB
    Write-Host ("第 {0} 轮：open_proxy_ms={1:N1}  关闭后专用={2} MB 工作集={3} MB 专用工作集={4} MB" -f $j, $v, $m.PrivateMB, $m.WorkingSetMB, $m.PrivateWorkSet)
}
Write-Host ("反复开关后专用内存：首轮={0} MB 末轮={1} MB 变化={2:N1} MB" -f $cycleMem[0], $cycleMem[-1], ($cycleMem[-1] - $cycleMem[0]))
Write-Host ("state: " + (Send-Cmd $r 'state'))
Stop-Resident $r
Write-Host '完成，探针进程已退出。'
