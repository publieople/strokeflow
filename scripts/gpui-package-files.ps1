#!/usr/bin/env pwsh
# 供便携包、安装器验证和发布归档检查共用；输出相对于包根目录的文件路径。
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$skill = Join-Path $root 'skills/strokeflow'
if ((Get-Item -LiteralPath (Join-Path $skill 'SKILL.md')).Length -eq 0) { throw 'SKILL.md 不能为空' }
'strokeflow.exe', 'strokeflow-gpui.exe', 'strokeflow-cli.exe', 'USAGE.md', 'LICENSE'
Get-ChildItem -LiteralPath $skill -Recurse -Force | ForEach-Object {
    if ($_.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "技能目录不能包含链接：$($_.FullName)" }
    if (-not $_.PSIsContainer) { [IO.Path]::GetRelativePath($root, $_.FullName) }
}
