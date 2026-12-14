#!/usr/bin/env pwsh
# GPUI 便携包：常驻/托盘 strokeflow.exe + GPUI 设置 strokeflow-gpui.exe + USAGE/LICENSE。
# 构建：cargo build --release -p strokeflow-win -p strokeflow-settings-gpui
# 用法：pwsh -File scripts/package-gpui.ps1 [-Version 0.1.0] [-SkipBuild]

param(
    [string]$Version,
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'requires PowerShell 7 (pwsh)' }

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Get-CrateVersion([string]$manifest) {
    (Select-String -Path $manifest -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
}

$appVersion = Get-CrateVersion 'strokeflow-win/Cargo.toml'
$gpuiVersion = Get-CrateVersion 'strokeflow-settings-gpui/Cargo.toml'
if (-not $Version) { $Version = $appVersion }
if ($appVersion -ne $gpuiVersion) {
    Write-Warning "版本不一致：strokeflow-win 是 $appVersion，strokeflow-settings-gpui 是 $gpuiVersion"
}

$triple = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
$arch = switch ($triple.Split('-')[0]) {
    'x86_64' { 'x64' }
    'aarch64' { 'arm64' }
    default { throw "unsupported host triple: $triple" }
}

function Enable-ReleasePathRemap {
    # 正式发行二进制不嵌入本机账户/工作树绝对路径（本地与 CI 都按各自环境做路径映射）。
    $entries = New-Object System.Collections.Generic.List[string]
    $rootFull = (Resolve-Path -LiteralPath $root).ProviderPath.TrimEnd('\')
    $entries.Add("--remap-path-prefix=$rootFull=/strokeflow")
    $userProfile = if ($env:USERPROFILE) { $env:USERPROFILE.TrimEnd('\') } else { '' }
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME.TrimEnd('\') } elseif ($userProfile) { Join-Path $userProfile '.cargo' } else { '' }
    $rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME.TrimEnd('\') } elseif ($userProfile) { Join-Path $userProfile '.rustup' } else { '' }
    if ($cargoHome) { $entries.Add("--remap-path-prefix=$cargoHome=/cargo") }
    if ($rustupHome) { $entries.Add("--remap-path-prefix=$rustupHome=/rustup") }
    if ($userProfile) { $entries.Add("--remap-path-prefix=$userProfile=/home") }
    if ($entries.Count -eq 0) { return }
    $separator = [string][char]0x1f
    if ($env:CARGO_ENCODED_RUSTFLAGS) {
        $env:CARGO_ENCODED_RUSTFLAGS = $env:CARGO_ENCODED_RUSTFLAGS + $separator + ($entries -join $separator)
    } else {
        $env:CARGO_ENCODED_RUSTFLAGS = ($entries -join $separator)
    }
    Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
}

if (-not $SkipBuild) {
    Enable-ReleasePathRemap
    cargo build --release -p strokeflow-win -p strokeflow-settings-gpui
    if ($LASTEXITCODE -ne 0) { throw 'cargo build --release failed' }
}

$resident = 'target/release/strokeflow-win.exe'
$settings = 'target/release/strokeflow-gpui.exe'
function Assert-NoLocalPaths([string]$path) {
    $bytes = [System.IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $path).Path)
    $text = [System.Text.Encoding]::Latin1.GetString($bytes)
    $needles = New-Object System.Collections.Generic.List[string]
    $workspaceRoot = (Resolve-Path -LiteralPath $root).ProviderPath.TrimEnd('\')
    $rootSlash = $workspaceRoot.Replace('\', '/')
    $needles.Add($workspaceRoot); $needles.Add($rootSlash)
    if ($env:USERPROFILE) {
        $profile = $env:USERPROFILE.TrimEnd('\')
        $needles.Add($profile); $needles.Add($profile.Replace('\', '/'))
    }
    foreach ($needle in $needles) {
        if ($needle -and $text.IndexOf($needle, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
            throw "发行二进制仍含本机路径（$needle）：$path；请检查 RUSTFLAGS 路径映射"
        }
    }
}
foreach ($exe in @($resident, $settings)) {
    if (-not (Test-Path -LiteralPath $exe)) { throw "缺少 $exe；先跑 cargo build --release" }
    Assert-NoLocalPaths $exe
}

$distRoot = Join-Path $root 'dist'
if (-not (Test-Path -LiteralPath $distRoot)) { New-Item -ItemType Directory -Path $distRoot | Out-Null }
$rootFull = (Resolve-Path -LiteralPath $root).ProviderPath.TrimEnd('\')
$distFull = (Resolve-Path -LiteralPath $distRoot).ProviderPath.TrimEnd('\')
if (-not $distFull.StartsWith($rootFull + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "dist 不在仓库里，拒绝打包：$distFull"
}

function Assert-SafeTarget([string]$path) {
    $full = [System.IO.Path]::GetFullPath($path)
    if (-not $full.StartsWith($distFull + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "拒绝操作 dist 之外的路径：$full"
    }
    if (Test-Path -LiteralPath $full) {
        $item = Get-Item -LiteralPath $full -Force
        if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
            throw "拒绝操作重解析点：$full"
        }
    }
    return $full
}

$name = "strokeflow-gpui-v$Version-$arch"
$dir = Assert-SafeTarget (Join-Path $distFull $name)
$zip = Assert-SafeTarget (Join-Path $distFull "$name.zip")
$expectedNames = @('strokeflow.exe', 'strokeflow-gpui.exe', 'USAGE.md', 'LICENSE')
if (Test-Path -LiteralPath $dir) {
    foreach ($item in Get-ChildItem -LiteralPath $dir -Force) {
        if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
            throw "打包目录里有目录或链接（$($item.Name)），请手动清理后再打包"
        }
        if ($item.Name -notin $expectedNames) {
            throw "打包目录里有意外文件（$($item.Name)），请手动清理后再打包"
        }
        Remove-Item -LiteralPath $item.FullName -Force
    }
} else {
    New-Item -ItemType Directory -Path $dir | Out-Null
}
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }

Copy-Item -LiteralPath $resident -Destination (Join-Path $dir 'strokeflow.exe')
Copy-Item -LiteralPath $settings -Destination (Join-Path $dir 'strokeflow-gpui.exe')
Copy-Item -LiteralPath 'USAGE.md' -Destination $dir
Copy-Item -LiteralPath 'LICENSE' -Destination $dir

$actual = (Get-ChildItem -LiteralPath $dir -Recurse -File | ForEach-Object Name | Sort-Object)
if (Compare-Object ($expectedNames | Sort-Object) $actual) { throw "unexpected package contents: $($actual -join ', ')" }
Compress-Archive -Path $dir -DestinationPath $zip
Write-Host "portable package: $zip"
Write-Host "  常驻/托盘：strokeflow.exe"
Write-Host "  GPUI 设置：strokeflow-gpui.exe"
