#!/usr/bin/env pwsh
# 发布前 PE 导入检查：禁止成品静态导入只在 Common-Controls v6 才有的入口
# （例如 comctl32.dll!TaskDialogIndirect），否则缺清单时进程在进 main 前就报“找不到入口”。
# 用法：pwsh -File scripts/check-pe-imports.ps1 -Path target/release/strokeflow-gpui.exe

param(
    [Parameter(Mandatory=$true)][string[]]$Path,
    [string[]]$Forbid = @('comctl32.dll:TaskDialogIndirect')
)

$ErrorActionPreference = 'Stop'

function Read-U16([byte[]]$bytes, [int]$offset) {
    return [BitConverter]::ToUInt16($bytes, $offset)
}
function Read-U32([byte[]]$bytes, [int]$offset) {
    return [BitConverter]::ToUInt32($bytes, $offset)
}
function Read-U64([byte[]]$bytes, [int]$offset) {
    return [BitConverter]::ToUInt64($bytes, $offset)
}
function Read-AsciiZ([byte[]]$bytes, [int]$offset) {
    $end = $offset
    while ($end -lt $bytes.Length -and $bytes[$end] -ne 0) { $end++ }
    return [System.Text.Encoding]::ASCII.GetString($bytes, $offset, $end - $offset)
}

function Get-PeImports([string]$filePath) {
    $bytes = [System.IO.File]::ReadAllBytes($filePath)
    if ($bytes.Length -lt 0x40 -or (Read-U16 $bytes 0) -ne 0x5A4D) {
        throw "$filePath 不是有效的 PE 文件（缺少 MZ 头）"
    }
    $peOffset = [int](Read-U32 $bytes 0x3C)
    if ((Read-U32 $bytes $peOffset) -ne 0x00004550) {
        throw "$filePath 缺少 PE 签名"
    }
    $coff = $peOffset + 4
    $sectionCount = Read-U16 $bytes ($coff + 2)
    $optionalSize = Read-U16 $bytes ($coff + 16)
    $optional = $coff + 20
    $magic = Read-U16 $bytes $optional
    if ($magic -ne 0x10B -and $magic -ne 0x20B) {
        throw "$filePath 可执行格式未知：0x$($magic.ToString('X'))"
    }
    $pe32Plus = ($magic -eq 0x20B)
    $dataDirs = $optional + $(if ($pe32Plus) { 112 } else { 96 })
    # 数据目录第 0 项是导出表，第 1 项（偏移 +8）才是导入表
    $importRva = Read-U32 $bytes ($dataDirs + 8)
    $sectionTable = $optional + $optionalSize
    $sections = @()
    for ($i = 0; $i -lt $sectionCount; $i++) {
        $s = $sectionTable + $i * 40
        $sections += [pscustomobject]@{
            VirtualAddress = Read-U32 $bytes ($s + 12)
            VirtualSize    = Read-U32 $bytes ($s + 8)
            RawPointer     = Read-U32 $bytes ($s + 20)
            RawSize        = Read-U32 $bytes ($s + 16)
        }
    }
    function Convert-Rva([uint32]$rva) {
        foreach ($section in $sections) {
            $span = [Math]::Max($section.VirtualSize, $section.RawSize)
            if ($rva -ge $section.VirtualAddress -and $rva -lt ($section.VirtualAddress + $span)) {
                return [int]($section.RawPointer + ($rva - $section.VirtualAddress))
            }
        }
        throw "$filePath 的 RVA 0x$($rva.ToString('X')) 不在任何节中"
    }

    $imports = @()
    if ($importRva -ne 0) {
        $descriptor = Convert-Rva $importRva
        while ($true) {
            $nameRva = Read-U32 $bytes ($descriptor + 12)
            if ($nameRva -eq 0) { break }
            $dll = Read-AsciiZ $bytes (Convert-Rva $nameRva)
            $thunkRva = Read-U32 $bytes $descriptor
            if ($thunkRva -eq 0) { $thunkRva = Read-U32 $bytes ($descriptor + 16) }
            $thunk = Convert-Rva $thunkRva
            $step = if ($pe32Plus) { 8 } else { 4 }
            $ordinalFlag = if ($pe32Plus) { [uint64]::Parse('9223372036854775808') } else { [uint64]2147483648 }
            while ($true) {
                $value = if ($pe32Plus) { Read-U64 $bytes $thunk } else { [uint64](Read-U32 $bytes $thunk) }
                if ($value -eq 0) { break }
                if (($value -band $ordinalFlag) -eq 0) {
                    $hintName = Convert-Rva ([uint32]$value)
                    $imports += [pscustomobject]@{ Dll = $dll; Name = (Read-AsciiZ $bytes ($hintName + 2)) }
                }
                $thunk += $step
            }
            $descriptor += 20
        }
    }
    return $imports
}

$rules = @()
foreach ($entry in $Forbid) {
    $parts = $entry.Split(':', 2)
    if ($parts.Count -ne 2 -or -not $parts[0] -or -not $parts[1]) {
        throw "无效的禁止规则：$entry（应为 dll:function）"
    }
    $rules += [pscustomobject]@{ Dll = $parts[0].Trim().ToLowerInvariant(); Name = $parts[1].Trim() }
}

$failed = $false
foreach ($item in $Path) {
    $resolved = (Resolve-Path -LiteralPath $item).Path
    $imports = Get-PeImports $resolved
    $hits = @()
    foreach ($rule in $rules) {
        foreach ($import in $imports) {
            $dllLeaf = [System.IO.Path]::GetFileName($import.Dll).ToLowerInvariant()
            if ($dllLeaf -eq $rule.Dll -and $import.Name -ieq $rule.Name) {
                $hits += "$dllLeaf!$($import.Name)"
            }
        }
    }
    if ($hits.Count -gt 0) {
        Write-Output "PE import check FAIL: $resolved -> $($hits -join ', ')"
        $failed = $true
    } else {
        Write-Output "PE import check ok: $resolved (imports=$($imports.Count), forbidden=$($rules | ForEach-Object { $_.Dll + '!' + $_.Name } | Sort-Object | Select-Object -Unique | Join-String -Separator ', '): none)"
    }
}
if ($failed) { exit 1 }
