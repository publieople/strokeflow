#!/usr/bin/env pwsh
# GPUI 便携包：常驻/托盘 strokeflow.exe + GPUI 设置 strokeflow-gpui.exe + CLI + skills/strokeflow + USAGE/LICENSE。
# 构建：cargo build --release -p strokeflow-win -p strokeflow-settings-gpui -p strokeflow-cli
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
    cargo build --release -p strokeflow-win -p strokeflow-settings-gpui -p strokeflow-cli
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
$cli = 'target/release/strokeflow-cli.exe'
foreach ($exe in @($resident, $settings, $cli)) {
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
$expectedNames = @(& "$PSScriptRoot/gpui-package-files.ps1")
if (Test-Path -LiteralPath $dir) {
    # 先验证完整目录，再自底向上只移除已知项，不递归删除未知内容。
    $items = @(Get-ChildItem -LiteralPath $dir -Force -Recurse)
    foreach ($item in $items) {
        $relative = [IO.Path]::GetRelativePath($dir, $item.FullName)
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "拒绝操作链接：$relative" }
        if ($item.PSIsContainer) {
            if ($relative -ne 'skills' -and $relative -ne 'skills\strokeflow' -and -not $relative.StartsWith('skills\strokeflow\')) {
                throw "打包目录里有意外目录：$relative"
            }
        } elseif ($relative -notin $expectedNames) { throw "打包目录里有意外文件：$relative" }
    }
    foreach ($item in $items | Sort-Object FullName -Descending) {
        if ($item.PSIsContainer) { [IO.Directory]::Delete($item.FullName) }
        else { Remove-Item -LiteralPath $item.FullName -Force }
    }
} else {
    New-Item -ItemType Directory -Path $dir | Out-Null
}
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }

Copy-Item -LiteralPath $resident -Destination (Join-Path $dir 'strokeflow.exe')
Copy-Item -LiteralPath $settings -Destination (Join-Path $dir 'strokeflow-gpui.exe')
Copy-Item -LiteralPath $cli -Destination $dir
New-Item -ItemType Directory -Path (Join-Path $dir 'skills') | Out-Null
Copy-Item -LiteralPath 'skills/strokeflow' -Destination (Join-Path $dir 'skills') -Recurse -Force
Copy-Item -LiteralPath 'USAGE.md' -Destination $dir
Copy-Item -LiteralPath 'LICENSE' -Destination $dir

$actual = (Get-ChildItem -LiteralPath $dir -Recurse -File -Force | ForEach-Object { [IO.Path]::GetRelativePath($dir, $_.FullName) } | Sort-Object)
if (Compare-Object ($expectedNames | Sort-Object) $actual) { throw "unexpected package contents: $($actual -join ', ')" }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($dir, $zip, [IO.Compression.CompressionLevel]::Optimal, $true)
Write-Host "portable package: $zip"
Write-Host "  常驻/托盘：strokeflow.exe"
Write-Host "  GPUI 设置：strokeflow-gpui.exe"
Write-Host "  CLI：strokeflow-cli.exe"
Write-Host "  技能：skills/strokeflow"
