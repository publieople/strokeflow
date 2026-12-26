#!/usr/bin/env pwsh
# 隔离静默安装、升级覆盖、卸载保留配置的端到端验证。
# 只在临时目录安装与卸载，不碰用户已安装实例；配置保留断言使用系统已知的 %APPDATA% 路径
# （Inno 的 {userappdata} 走已知文件夹 API，不受 $env:APPDATA 影响），测试结束会清理本次写入的哨兵文件。
# 用法：pwsh -File scripts/verify-installer.ps1 -SetupPath dist/strokeflow-gpui-setup-v0.1.1-x64.exe [-ExpectedVersion 0.1.1]

param(
    [Parameter(Mandatory=$true)][string]$SetupPath,
    [string]$ExpectedVersion = '',
    [string]$WorkRoot = ''
)

$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'requires PowerShell 7 (pwsh)' }

$setup = (Resolve-Path -LiteralPath $SetupPath).Path
$tempBase = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [System.IO.Path]::GetTempPath() }
if (-not $WorkRoot) { $WorkRoot = Join-Path $tempBase 'strokeflow-installer-test' }
$workFull = [System.IO.Path]::GetFullPath($WorkRoot).TrimEnd('\')
$baseFull = [System.IO.Path]::GetFullPath($tempBase).TrimEnd('\')
if ($workFull.Length -le $baseFull.Length -or -not $workFull.StartsWith($baseFull + '\', [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "WorkRoot 必须位于临时目录下：$workFull"
}
if (Test-Path -LiteralPath $workFull) { Remove-Item -LiteralPath $workFull -Recurse -Force }
New-Item -ItemType Directory -Path $workFull -Force | Out-Null

$installDir = Join-Path $workFull 'install'
$userAppData = [Environment]::GetFolderPath('ApplicationData')
if (-not $userAppData) { throw '无法取得当前用户的 %APPDATA% 目录' }
$sentinelDir = Join-Path $userAppData 'strokeflow'
$sentinel = Join-Path $sentinelDir 'config.toml'
$sentinelText = '# sentinel config kept by uninstall test'
if (Test-Path -LiteralPath $sentinel) {
    throw "检测到现有用户配置 $sentinel，隔离安装验证要求干净环境，拒绝覆盖；请在干净的 CI runner 中运行"
}
$sentinelDirExisted = Test-Path -LiteralPath $sentinelDir
New-Item -ItemType Directory -Path $sentinelDir -Force | Out-Null
Set-Content -LiteralPath $sentinel -Value $sentinelText -Encoding utf8

$uninstallKeyName = '{01A2602B-E786-748E-9836-13D30FD66AAD}_is1'
$uninstallRoots = @(
    'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKCU:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall'
)

function Get-UninstallEntry {
    foreach ($root in $uninstallRoots) {
        $path = Join-Path $root $uninstallKeyName
        if (Test-Path -LiteralPath $path) {
            return Get-ItemProperty -LiteralPath $path -ErrorAction Stop
        }
    }
    return $null
}

function Invoke-Process {
    param(
        [Parameter(Mandatory=$true)][string]$FilePath,
        [string[]]$Arguments = @(),
        [int]$TimeoutMs = 120000,
        [string]$Label = ''
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $FilePath
    $psi.Arguments = ($Arguments | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' '
    $psi.UseShellExecute = $false
    if ($Arguments -contains '--json') {
        # --json 时标准输出必须是纯 JSON，不能混入编码或提示语。
        $psi.RedirectStandardOutput = $true
        $psi.RedirectStandardError = $true
    }
    $psi.CreateNoWindow = $true
    $psi.WorkingDirectory = $workFull
    $process = [System.Diagnostics.Process]::Start($psi)
    if (-not $process.WaitForExit($TimeoutMs)) {
        try { $process.Kill($true) } catch {}
        throw "$Label 超时（${TimeoutMs} ms）"
    }
    if ($psi.RedirectStandardOutput) {
        $script:LastProcessOutput = $process.StandardOutput.ReadToEnd()
        $script:LastProcessError = $process.StandardError.ReadToEnd()
    }
    return $process.ExitCode
}

function Install-Strokeflow([string]$label) {
    $code = Invoke-Process -FilePath $setup -Arguments @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/NOICONS', "/DIR=$installDir") -TimeoutMs 180000 -Label $label
    if ($code -ne 0) { throw "$label 退出码 $code" }
}

function Assert-InstalledFiles {
    foreach ($name in ($packageFiles + 'unins000.exe')) {
        if (-not (Test-Path -LiteralPath (Join-Path $installDir $name))) { throw "安装目录缺少 $name" }
    }
    foreach ($old in @('strokeflow-win.exe', 'strokeflow-settings.exe')) {
        if (Test-Path -LiteralPath (Join-Path $installDir $old)) { throw "安装目录不应残留旧文件 $old" }
    }
}

function Assert-UninstallEntry {
    $entry = Get-UninstallEntry
    if (-not $entry) { throw "缺少卸载注册项 $uninstallKeyName" }
    # Inno Setup 未设置 UninstallDisplayName 时默认显示 `AppName version AppVersion`
    $expectedDisplayName = if ($ExpectedVersion) { "strokeflow version $ExpectedVersion" } else { 'strokeflow version ' }
    if ($ExpectedVersion) {
        if ($entry.DisplayName -ne $expectedDisplayName) {
            throw "卸载项 DisplayName 异常：$($entry.DisplayName)，期望 $expectedDisplayName"
        }
    } elseif (-not ([string]$entry.DisplayName).StartsWith($expectedDisplayName, [System.StringComparison]::Ordinal)) {
        throw "卸载项 DisplayName 异常：$($entry.DisplayName)，期望以 '$expectedDisplayName' 开头"
    }
    if ($ExpectedVersion -and $entry.DisplayVersion -ne $ExpectedVersion) {
        throw "卸载项 DisplayVersion 是 $($entry.DisplayVersion)，期望 $ExpectedVersion"
    }
}

$packageFiles = @(& "$PSScriptRoot/gpui-package-files.ps1")
try {
    Install-Strokeflow '首次安装'
    Assert-InstalledFiles
    Assert-UninstallEntry

    $helpCode = Invoke-Process -FilePath (Join-Path $installDir 'strokeflow-gpui.exe') -Arguments @('--help') -TimeoutMs 15000 -Label 'strokeflow-gpui --help'
    if ($helpCode -ne 0) { throw "strokeflow-gpui --help 退出码 $helpCode" }

    $cli = Join-Path $installDir 'strokeflow-cli.exe'
    $helpCode = Invoke-Process -FilePath $cli -Arguments @('--help') -TimeoutMs 15000 -Label 'strokeflow-cli --help'
    if ($helpCode -ne 0) { throw "strokeflow-cli --help 退出码 $helpCode" }

    # 隔离验证只用临时目录里的配置，不碰 %APPDATA%\strokeflow。
    $cliConfig = Join-Path $workFull 'cli-config.toml'
    # 不带 BOM 的 UTF-8，CLI 按字节读入后交给 TOML 解析。
    [IO.File]::WriteAllText($cliConfig, @(
        '# 隔离验证用最小配置，只用来确认 CLI 的 JSON 契约'
        '[recognizer]'
        'min_segment_px = 24.0'
        'initial_move_px = 4.0'
    ) -join "`n`n" + "`n", [Text.UTF8Encoding]::new($false))
    $validateCode = Invoke-Process -FilePath $cli -Arguments @('--config', $cliConfig, '--json', 'config', 'validate') -TimeoutMs 15000 -Label 'strokeflow-cli config validate'
    # 标准输出必须是纯 JSON；这份最小配置一定能通过校验，所以退出码必须是 0 且 valid 为真。
    try { $report = $LastProcessOutput | ConvertFrom-Json } catch { throw "strokeflow-cli --json 输出不是 JSON：$LastProcessOutput" }
    if ($report.PSObject.Properties.Name -notcontains 'revision') { throw "config validate 输出缺少 revision：$LastProcessOutput" }
    if ($validateCode -ne 0) { throw "strokeflow-cli config validate 退出码 $validateCode：$LastProcessOutput" }
    if (-not $report.valid) { throw "最小配置应通过校验：$LastProcessOutput" }

    $baseline = @{}
    foreach ($name in $packageFiles) {
        $baseline[$name] = (Get-FileHash -LiteralPath (Join-Path $installDir $name) -Algorithm SHA256).Hash
    }

    # 模拟旧版双 exe 残留与被改写的常驻程序，覆盖安装应清旧名称并覆盖回新文件
    Set-Content -LiteralPath (Join-Path $installDir 'strokeflow-win.exe') -Value 'old resident' -Encoding ascii
    Set-Content -LiteralPath (Join-Path $installDir 'strokeflow-settings.exe') -Value 'old settings' -Encoding ascii
    Set-Content -LiteralPath (Join-Path $installDir 'strokeflow.exe') -Value 'stale resident' -Encoding ascii

    Install-Strokeflow '覆盖安装'
    Assert-InstalledFiles
    Assert-UninstallEntry
    foreach ($name in $packageFiles) {
        $hash = (Get-FileHash -LiteralPath (Join-Path $installDir $name) -Algorithm SHA256).Hash
        if ($hash -ne $baseline[$name]) { throw "覆盖安装后 $name 未被替换" }
    }
    if (-not (Test-Path -LiteralPath $sentinel)) { throw '安装过程删除了用户配置' }
    if (((Get-Content -LiteralPath $sentinel -Raw).Trim()) -ne $sentinelText) { throw '安装过程改写了用户配置' }

    $uninstaller = Join-Path $installDir 'unins000.exe'
    $uninstallCode = Invoke-Process -FilePath $uninstaller -Arguments @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') -TimeoutMs 120000 -Label '静默卸载'
    if ($uninstallCode -ne 0) { throw "静默卸载退出码 $uninstallCode" }

    $deadline = (Get-Date).AddSeconds(60)
    while ($true) {
        $entry = Get-UninstallEntry
        $gone = -not (Test-Path -LiteralPath (Join-Path $installDir 'strokeflow.exe')) -and
            -not (Test-Path -LiteralPath (Join-Path $installDir 'strokeflow-gpui.exe')) -and
            -not (Test-Path -LiteralPath $uninstaller)
        if (-not $entry -and $gone) { break }
        if ((Get-Date) -ge $deadline) { throw '静默卸载未在 60 秒内完成' }
        Start-Sleep -Milliseconds 500
    }

    foreach ($name in ($packageFiles + @('strokeflow-win.exe', 'strokeflow-settings.exe', 'unins000.exe'))) {
        if (Test-Path -LiteralPath (Join-Path $installDir $name)) { throw "卸载后仍残留 $name" }
    }
    if (Get-UninstallEntry) { throw '卸载后仍未清理卸载注册项' }
    if (-not (Test-Path -LiteralPath $sentinel)) { throw '卸载删除了 %APPDATA%\strokeflow\config.toml' }
    if (((Get-Content -LiteralPath $sentinel -Raw).Trim()) -ne $sentinelText) { throw '卸载改写了 %APPDATA%\strokeflow\config.toml' }

    Write-Host "installer verification ok: $setup"
} finally {
    if (Test-Path -LiteralPath $sentinel) { Remove-Item -LiteralPath $sentinel -Force }
    if (-not $sentinelDirExisted -and (Test-Path -LiteralPath $sentinelDir)) {
        if (@(Get-ChildItem -LiteralPath $sentinelDir -Force).Count -eq 0) {
            Remove-Item -LiteralPath $sentinelDir -Force
        }
    }
}
