#!/usr/bin/env pwsh
# 给 GPUI 设置界面截一张图：用 PrintWindow(PW_RENDERFULLCONTENT) 取窗口自身画面，不抢焦点、不动鼠标。
# 自测只用配置副本，并在结束时自动退出探针进程（--hold-ms）。
# 用法：pwsh -File strokeflow-settings-gpui/scripts/capture.ps1 -Page gestures -Out .scratch\gpui-phase1-gestures.png [-Config <copy>] [-HoldMs 6000]

param(
    [string]$Page = 'gestures',
    [Parameter(Mandatory=$true)][string]$Out,
    [string]$Exe,
    [string]$Config,
    [int]$HoldMs = 6000,
    [int]$SelectRow = -1,
    [switch]$SceneManager,
    [int]$Width = 0,
    [int]$Height = 0,
    [switch]$OpenDetail
)

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'requires PowerShell 7 (pwsh)' }
$crateRoot = Split-Path -Parent $PSScriptRoot
$repoRoot = Split-Path -Parent $crateRoot
if (-not $Exe) {
    foreach ($candidate in @("$repoRoot\target\release\strokeflow-gpui.exe", "$repoRoot\target\debug\strokeflow-gpui.exe")) {
        if (Test-Path $candidate) { $Exe = $candidate; break }
    }
    if (-not $Exe) { throw '找不到 strokeflow-gpui.exe，先 cargo build -p strokeflow-settings-gpui' }
}
if (-not (Test-Path $Exe)) { throw "找不到可执行文件：$Exe" }
if (-not $Config) {
    $Config = Join-Path ([System.IO.Path]::GetTempPath()) 'strokeflow-gpui-shot.toml'
    $real = Join-Path $env:APPDATA 'strokeflow\config.toml'
    if (Test-Path $real) { Copy-Item $real $Config -Force } else { throw "找不到真实配置 $real" }
}

$helper = @'
using System;
using System.Runtime.InteropServices;
public static class GpuiSettingsCapture {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint flags);
    public const uint PW_RENDERFULLCONTENT = 2;
}
'@
Add-Type -TypeDefinition $helper -Language CSharp
Add-Type -AssemblyName System.Drawing

$stderrFile = Join-Path ([System.IO.Path]::GetTempPath()) ("strokeflow-gpui-shot-" + $Page + ".err")
Remove-Item $stderrFile -ErrorAction SilentlyContinue
$appArgs = @('--config', $Config, '--page', $Page, '--no-focus', '--hold-ms', "$HoldMs")
if ($SelectRow -ge 0) { $appArgs += @('--select', "$SelectRow") }
if ($SceneManager) { $appArgs += '--scene-manager' }
if ($Width -gt 0) { $appArgs += @('--width', "$Width") }
if ($Height -gt 0) { $appArgs += @('--height', "$Height") }
if ($OpenDetail) { $appArgs += '--open-detail' }
$proc = Start-Process -FilePath $Exe -ArgumentList $appArgs -PassThru -RedirectStandardError $stderrFile

$deadline = (Get-Date).AddSeconds(25)
$hwnd = [IntPtr]::Zero
while ((Get-Date) -lt $deadline) {
    $p = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
    if (-not $p) { break }
    $p.Refresh()
    if ($p.MainWindowHandle -ne [IntPtr]::Zero) { $hwnd = $p.MainWindowHandle; break }
    Start-Sleep -Milliseconds 60
}
if ($hwnd -eq [IntPtr]::Zero) { try { $proc.Kill() } catch {}; Write-Host ('等不到窗口，stderr：' + (Get-Content $stderrFile -Raw -ErrorAction SilentlyContinue)); exit 1 }
Start-Sleep -Milliseconds 1200

$rect = New-Object GpuiSettingsCapture+RECT
[GpuiSettingsCapture]::GetWindowRect($hwnd, [ref]$rect) | Out-Null
$w = $rect.Right - $rect.Left; $h = $rect.Bottom - $rect.Top
$bitmap = New-Object System.Drawing.Bitmap $w, $h
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$hdc = $graphics.GetHdc()
$ok = [GpuiSettingsCapture]::PrintWindow($hwnd, $hdc, [GpuiSettingsCapture]::PW_RENDERFULLCONTENT)
$graphics.ReleaseHdc($hdc)
$graphics.Dispose()
$dir = Split-Path -Parent $Out
if ($dir -and -not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
$bitmap.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$bitmap.Dispose()
Write-Host ("截图：{0} ({1}x{2}, PrintWindow={3}, page={4})" -f $Out, $w, $h, $ok, $Page)
try { $proc.WaitForExit(15000) | Out-Null } catch {}
if (-not $proc.HasExited) { try { $proc.Kill() } catch {} }
