# Stage 1 Bootstrap Pipeline (Hybrid)
# Stage 0 Rust candlec: lexer/parser/semantic → CIR dump
# Stage 1 Candle codegen (bootstrap/codegen/codegen.candle): CIR dump → LLVM IR
# clang: LLVM IR → executable

$ErrorActionPreference = "Continue"
$projectRoot = Split-Path -Parent $PSScriptRoot
$buildDir = "$projectRoot\build\bootstrap"
$toolchain = if (Test-Path "$projectRoot\target\release\candlec.exe") { "$projectRoot\target\release\candlec.exe" } else { "$projectRoot\target\debug\candlec.exe" }
$utf8 = New-Object System.Text.UTF8Encoding $false

if (-not (Test-Path $buildDir)) { New-Item -ItemType Directory -Path $buildDir -Force | Out-Null }

$sourceFile = if ($args.Count -gt 0) { $args[0] } else { "$projectRoot\examples\factorial.candle" }
$sourceName = [System.IO.Path]::GetFileNameWithoutExtension($sourceFile)

Write-Host "=== Stage 1 Bootstrap (Hybrid) ===" -ForegroundColor Cyan
Write-Host "Source: $sourceFile"

# Build Candle codegen
Write-Host "[1/3] Building codegen.candle..."
& $toolchain build "$projectRoot\bootstrap\codegen\codegen.candle" -o "$buildDir\codegen.exe" 2>$null
if (-not (Test-Path "$buildDir\codegen.exe")) { Write-Host "FAIL: codegen build" -ForegroundColor Red; exit 1 }

# Stage 0 frontend → CIR dump
Write-Host "[2/3] Stage 0 frontend -> CIR dump..."
$cirDump = & $toolchain emit cir-stable-dump $sourceFile 2>$null
$diags = ($cirDump -split "`n") | Where-Object { $_ -match "^D\|" }
if ($diags) {
    Write-Host "  WARNING: ${($diags | Measure-Object).Count} diagnostics" -ForegroundColor Yellow
    $diags | Select-Object -First 3 | ForEach-Object { Write-Host "    $_" }
}
[System.IO.File]::WriteAllText("$buildDir\input.candle", ($cirDump -join "`n"), $utf8)

# Stage 1 codegen → LLVM IR → link
Write-Host "[3/3] Stage 1 codegen -> IR -> link..."
$llvmIR = & $buildDir\codegen.exe 2>$null
$unknown = ($llvmIR -split "`n") | Where-Object { $_ -match "unknown instruction kind" }
if ($unknown) { Write-Host "  FAIL: unknown kinds" -ForegroundColor Red; $unknown | ForEach-Object { Write-Host "    $_" }; exit 1 }

[System.IO.File]::WriteAllText("$buildDir\$sourceName.ll", ($llvmIR -join "`n"), $utf8)

$outExe = "$buildDir\$sourceName.exe"
& clang "$buildDir\$sourceName.ll" "$projectRoot\target\release\candle_runtime.lib" -lws2_32 -lntdll -luserenv -o $outExe 2>$null
if (-not (Test-Path $outExe)) { Write-Host "FAIL: link" -ForegroundColor Red; exit 1 }

# Compare
Write-Host "`nStage 1:" -ForegroundColor Cyan
$s1 = & $outExe
Write-Host "Stage 0:" -ForegroundColor Gray
$s0 = & $toolchain run $sourceFile 2>$null

if (($s1 -join "`n").Trim() -eq ($s0 -join "`n").Trim()) {
    Write-Host "`nPASS" -ForegroundColor Green
} else {
    Write-Host "`nMISMATCH: S1='$s1' S0='$s0'" -ForegroundColor Red
    exit 1
}
