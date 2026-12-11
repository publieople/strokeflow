#!/usr/bin/env pwsh
# 便携包：release 构建两个 exe，组装成解压即用的目录，压成带版本号与架构的 zip。
# 用法：pwsh -File scripts/package-portable.ps1 [-Version 0.1.0] [-SkipBuild]
# 目录里只放下面列出的四个文件，不带任何用户配置；配置由程序首次运行时自己生成。

param(
    [string]$Version,
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'requires PowerShell 7 (pwsh)' }

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $Version) {
    $Version = (Select-String -Path 'strokeflow-win/Cargo.toml' -Pattern '^version\s*=\s*"(.+)"' |
        Select-Object -First 1).Matches[0].Groups[1].Value
}

$triple = (rustc -vV | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
$arch = switch ($triple.Split('-')[0]) {
    'x86_64' { 'x64' }
    'aarch64' { 'arm64' }
    default { throw "unsupported host triple: $triple" }
}

if (-not $SkipBuild) {
    cargo build --workspace --release
    if ($LASTEXITCODE -ne 0) { throw 'cargo build --workspace --release failed' }
}

$name = "strokeflow-v$Version-$arch"
$dir = Join-Path 'dist' $name
$zip = Join-Path 'dist' "$name.zip"
Remove-Item $dir, $zip -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Path $dir | Out-Null

$files = @(
    'target/release/strokeflow-win.exe',
    'target/release/strokeflow-settings.exe',
    'USAGE.md',
    'LICENSE'
)
foreach ($file in $files) { Copy-Item $file $dir }

# 自检：目录里只能有这四个文件，%APPDATA%\strokeflow\config.toml 不会被打进来
$expected = ($files | ForEach-Object { Split-Path $_ -Leaf }) | Sort-Object
$actual = (Get-ChildItem $dir -Recurse -File | ForEach-Object Name) | Sort-Object
if (Compare-Object $expected $actual) { throw "unexpected package contents: $($actual -join ', ')" }

Compress-Archive -Path $dir -DestinationPath $zip

$archive = [System.IO.Compression.ZipFile]::OpenRead((Resolve-Path $zip))
try { $packed = $archive.Entries | ForEach-Object { [System.IO.Path]::GetFileName($_.FullName) } | Sort-Object } finally { $archive.Dispose() }
if (Compare-Object $expected $packed) { throw "unexpected zip entries: $($packed -join ', ')" }

Write-Host "portable package: $((Resolve-Path $zip).Path)"
