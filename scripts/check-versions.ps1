#!/usr/bin/env pwsh
# 版本一致性检查：strokeflow-win、strokeflow-settings-gpui、安装器默认版本与可选的 release tag 必须一致。
# 用法：pwsh -File scripts/check-versions.ps1 [-Tag v0.1.1] [-Root <仓库根>] [-SelfTest]

param(
    [string]$Tag = '',
    [string]$Root = (Split-Path -Parent $PSScriptRoot),
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'requires PowerShell 7 (pwsh)' }

function Read-CrateVersion([string]$manifest) {
    if (-not (Test-Path -LiteralPath $manifest)) { throw "缺少 $manifest" }
    $match = Select-String -Path $manifest -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $match) { throw "无法从 $manifest 读取版本号" }
    return $match.Matches[0].Groups[1].Value
}

function Read-InstallerVersion([string]$iss) {
    if (-not (Test-Path -LiteralPath $iss)) { throw "缺少 $iss" }
    $match = Select-String -Path $iss -Pattern '^\s*#define\s+MyAppVersion\s+"([^"]+)"' | Select-Object -First 1
    if (-not $match) { throw "无法从 $iss 读取 MyAppVersion 默认值" }
    return $match.Matches[0].Groups[1].Value
}

function Normalize-ReleaseTag([string]$value) {
    if (-not $value) { return $null }
    $text = $value.Trim()
    if (-not $text.StartsWith('v')) { throw "release tag 应以 v 开头：$text" }
    $version = $text.Substring(1)
    if ($version -notmatch '^\d+\.\d+\.\d+([-+][0-9A-Za-z.-]+)?$') { throw "release tag 格式无效：$text" }
    return $version
}

function Assert-VersionsMatch([string]$expected, [string]$win, [string]$gpui, [string]$installer, [string]$expectedLabel = 'release tag') {
    $entries = New-Object System.Collections.Generic.List[object]
    if ($expected) { $entries.Add([pscustomobject]@{ Source = $expectedLabel; Version = $expected }) }
    $entries.Add([pscustomobject]@{ Source = 'strokeflow-win/Cargo.toml'; Version = $win })
    $entries.Add([pscustomobject]@{ Source = 'strokeflow-settings-gpui/Cargo.toml'; Version = $gpui })
    $entries.Add([pscustomobject]@{ Source = 'installer/strokeflow-gpui.iss 默认 MyAppVersion'; Version = $installer })
    $distinct = @($entries | ForEach-Object Version | Select-Object -Unique)
    if ($distinct.Count -ne 1) {
        $detail = ($entries | ForEach-Object { "$($_.Source)=$($_.Version)" }) -join '; '
        throw "版本不一致：$detail"
    }
    return $distinct[0]
}

if ($SelfTest) {
    if ((Assert-VersionsMatch '' '1.2.3' '1.2.3' '1.2.3') -ne '1.2.3') { throw 'SelfTest 内部一致应通过' }
    if ((Assert-VersionsMatch '1.2.3' '1.2.3' '1.2.3' '1.2.3') -ne '1.2.3') { throw 'SelfTest tag 一致应通过' }
    foreach ($case in @(
        @('', '1.2.3', '1.2.4', '1.2.3'),
        @('1.2.5', '1.2.3', '1.2.3', '1.2.3'),
        @('', '1.2.3', '1.2.3', '0.1.1')
    )) {
        $failed = $false
        try { Assert-VersionsMatch $case[0] $case[1] $case[2] $case[3] | Out-Null } catch { $failed = $true }
        if (-not $failed) { throw "SelfTest 预期不一致失败：$($case -join ', ')" }
    }
    if ((Normalize-ReleaseTag 'v1.2.3') -ne '1.2.3') { throw 'SelfTest tag 解析失败' }
    foreach ($bad in @('1.2.3', 'v', 'v1.2', 'vx.y.z')) {
        $failed = $false
        try { Normalize-ReleaseTag $bad | Out-Null } catch { $failed = $true }
        if (-not $failed) { throw "SelfTest 应拒绝无效 tag：$bad" }
    }
    Write-Host 'check-versions self-test ok'
    return
}

$win = Read-CrateVersion (Join-Path $Root 'strokeflow-win/Cargo.toml')
$gpui = Read-CrateVersion (Join-Path $Root 'strokeflow-settings-gpui/Cargo.toml')
$installer = Read-InstallerVersion (Join-Path $Root 'installer/strokeflow-gpui.iss')
$tagVersion = Normalize-ReleaseTag $Tag
$version = Assert-VersionsMatch $tagVersion $win $gpui $installer
Write-Host "version check ok: $version"
Write-Output $version
