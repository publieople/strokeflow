#!/usr/bin/env pwsh
# 给 GPUI 探针窗口截一张图：用 PrintWindow(PW_RENDERFULLCONTENT) 取窗口自身画面，不抢焦点、不动鼠标。
# 用法：pwsh -File strokeflow-settings-gpui-probe/scripts/capture-window.ps1 -Out <png 路径> [-Exe <path>] [-Config <path>]

param(
    [Parameter(Mandatory=$true)][string]$Out,
    [string]$Exe,
    [string]$Config,
    [switch]$RealConfig,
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
if ($RealConfig) {
    $probeArgs = @('--hold-ms', "$HoldMs")
} else {
    if (-not $Config) {
        $Config = Join-Path ([System.IO.Path]::GetTempPath()) 'strokeflow-gpui-probe-shot.toml'
        $real = Join-Path $env:APPDATA 'strokeflow\config.toml'
        if (Test-Path $real) { Copy-Item $real $Config -Force } else { throw "找不到真实配置 $real" }
    }
    $probeArgs = @('--hold-ms', "$HoldMs", '--config', $Config)
}

$helper = @'
using System;
using System.Runtime.InteropServices;
public static class GpuiProbeCapture {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint flags);
    public const uint PW_RENDERFULLCONTENT = 2;
}
'@
Add-Type -TypeDefinition $helper -Language CSharp
Add-Type -AssemblyName System.Drawing

$stderrFile = Join-Path ([System.IO.Path]::GetTempPath()) 'strokeflow-gpui-probe-shot.err'
Remove-Item $stderrFile -ErrorAction SilentlyContinue
$process = Start-Process -FilePath $Exe -ArgumentList $probeArgs -PassThru -RedirectStandardError $stderrFile

$deadline = (Get-Date).AddSeconds(30)
$hwnd = [IntPtr]::Zero
while ((Get-Date) -lt $deadline) {
    $p = Get-Process -Id $process.Id -ErrorAction SilentlyContinue
    if ($p -and $p.MainWindowHandle -ne [IntPtr]::Zero) { $hwnd = $p.MainWindowHandle; break }
    Start-Sleep -Milliseconds 50
}
if ($hwnd -eq [IntPtr]::Zero) { Write-Host '找不到探针窗口'; try { $process.Kill() } catch {}; exit 1 }
Start-Sleep -Milliseconds 1200

$rect = New-Object GpuiProbeCapture+RECT
[GpuiProbeCapture]::GetWindowRect($hwnd, [ref]$rect) | Out-Null
$w = $rect.Right - $rect.Left; $h = $rect.Bottom - $rect.Top
Write-Host "窗口矩形：$($rect.Left),$($rect.Top) ${w}x${h}"
$bitmap = New-Object System.Drawing.Bitmap $w, $h
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$hdc = $graphics.GetHdc()
$ok = [GpuiProbeCapture]::PrintWindow($hwnd, $hdc, [GpuiProbeCapture]::PW_RENDERFULLCONTENT)
$graphics.ReleaseHdc($hdc)
$graphics.Dispose()
Write-Host "PrintWindow=$ok"
$dir = Split-Path -Parent $Out
if ($dir -and -not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
$bitmap.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bitmap.Dispose()
try { $process.WaitForExit(15000) | Out-Null } catch { try { $process.Kill() } catch {} }
Write-Host "已写入 $Out"
