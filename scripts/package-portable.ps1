#!/usr/bin/env pwsh
# 便携包：只打一个可执行文件 target\release\strokeflow.exe，压成解压即用的目录与带版本号的 zip。
# 同一个文件既是常驻手势引擎（不带参数），也是设置窗口（strokeflow.exe --settings）。
# 构建：cargo build --release -p strokeflow-settings-iced --bin strokeflow
# 用法：pwsh -File scripts/package-portable.ps1 [-Version 0.1.0] [-SkipBuild]
# 目录里只放下面列出的三个文件，不带任何用户配置；配置由程序首次运行时自己生成。

param(
    [string]$Version,
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'requires PowerShell 7 (pwsh)' }

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

# 打包目标只有一个：原生化之后的单文件。
$crate = 'strokeflow-settings-iced'
$bin = 'strokeflow'
$exe = "$bin.exe"

function Get-CrateVersion([string]$manifest) {
    (Select-String -Path $manifest -Pattern '^version\s*=\s*"(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
}

$crateVersion = Get-CrateVersion "$crate/Cargo.toml"
$appVersion = Get-CrateVersion 'strokeflow-win/Cargo.toml'
if ($crateVersion -ne $appVersion) {
    Write-Warning "版本不一致：$crate 是 $crateVersion，strokeflow-win 是 $appVersion；CI 按 strokeflow-win 的版本打标签。"
}
if (-not $Version) { $Version = $crateVersion }

$triple = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
$arch = switch ($triple.Split('-')[0]) {
    'x86_64' { 'x64' }
    'aarch64' { 'arm64' }
    default { throw "unsupported host triple: $triple" }
}

if (-not $SkipBuild) {
    cargo build --release -p $crate --bin $bin
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release -p $crate --bin $bin failed" }
}

$exePath = "target/release/$exe"
if (-not (Test-Path -LiteralPath $exePath)) {
    throw "缺少 $exePath；先跑 cargo build --release -p $crate --bin $bin"
}

# 产物只落在仓库的 dist 下：先把路径钉死，删除前逐个检查，
# 目录外路径、指向别处的重解析点一律拒绝，不做递归删除。
$distRoot = Join-Path $root 'dist'
if (-not (Test-Path -LiteralPath $distRoot)) {
    New-Item -ItemType Directory -Path $distRoot | Out-Null
}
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

$name = "strokeflow-v$Version-$arch"
$files = @(
    "target/release/$exe",
    'USAGE.md',
    'LICENSE'
)

$dir = Assert-SafeTarget (Join-Path $distFull $name)
$zip = Assert-SafeTarget (Join-Path $distFull "$name.zip")

# 打包目录里只清白名单文件，剩下的不碰：目录里出现别的东西说明有人动过，交给人处理。
$whitelist = @($exe, 'USAGE.md', 'LICENSE', 'strokeflow-win.exe', 'strokeflow-settings.exe')
if (Test-Path -LiteralPath $dir) {
    foreach ($item in Get-ChildItem -LiteralPath $dir -Force) {
        if ($item.PSIsContainer -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
            throw "打包目录里有目录或链接（$($item.Name)），请手动清理后再打包"
        }
        if ($item.Name -notin $whitelist) {
            throw "打包目录里有意外文件（$($item.Name)），请手动清理后再打包"
        }
        Remove-Item -LiteralPath $item.FullName -Force
    }
} else {
    New-Item -ItemType Directory -Path $dir | Out-Null
}
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }

foreach ($file in $files) { Copy-Item -LiteralPath $file -Destination $dir }

# 自检：目录里只能有这三个文件，%APPDATA%\strokeflow\config.toml 不会被打进来
$expected = ($files | ForEach-Object { Split-Path $_ -Leaf }) | Sort-Object
$actual = (Get-ChildItem -LiteralPath $dir -Recurse -File | ForEach-Object Name) | Sort-Object
if (Compare-Object $expected $actual) { throw "unexpected package contents: $($actual -join ', ')" }

Compress-Archive -Path $dir -DestinationPath $zip

$archive = [System.IO.Compression.ZipFile]::OpenRead($zip)
try { $packed = $archive.Entries | ForEach-Object { [System.IO.Path]::GetFileName($_.FullName) } | Sort-Object } finally { $archive.Dispose() }
if (Compare-Object $expected $packed) { throw "unexpected zip entries: $($packed -join ', ')" }

Write-Host "portable package: $zip"
Write-Host "  常驻手势引擎：$exe"
Write-Host "  设置窗口：    $exe --settings"
