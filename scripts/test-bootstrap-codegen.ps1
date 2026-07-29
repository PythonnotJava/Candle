# Test Bootstrap Codegen Pipeline
# Verifies: CIR stable dump -> Bootstrap Codegen -> LLVM IR -> link -> run

$ErrorActionPreference = "Continue"

Write-Host "=== Bootstrap Codegen E2E Test ===" -ForegroundColor Cyan

# Step 1: Generate CIR stable dump from factorial.candle
Write-Host "[1/4] Generating CIR stable dump..." -ForegroundColor Yellow
$cirDump = & cargo run --bin candlec -- emit cir-stable-dump examples/factorial.candle 2>$null
if (-not $cirDump) {
    Write-Host "FAIL: Could not generate CIR dump" -ForegroundColor Red
    exit 1
}

# Step 2: Feed dump to bootstrap codegen
Write-Host "[2/4] Running bootstrap codegen..." -ForegroundColor Yellow
if (-not (Test-Path "build/bootstrap")) { New-Item -ItemType Directory -Path "build/bootstrap" -Force | Out-Null }
# Write UTF-8 without BOM (PS 5.1 compatible)
$utf8NoBom = New-Object System.Text.UTF8Encoding $false
[System.IO.File]::WriteAllText("$PWD/build/bootstrap/input.candle", ($cirDump -join "`n"), $utf8NoBom)
$llvmIR = & bootstrap/codegen/codegen.exe 2>&1
if (-not $llvmIR) {
    Write-Host "FAIL: Bootstrap codegen produced no output" -ForegroundColor Red
    exit 1
}

# Step 3: Compile LLVM IR with clang
Write-Host "[3/4] Compiling LLVM IR..." -ForegroundColor Yellow
[System.IO.File]::WriteAllText("$PWD/build/bootstrap/factorial_bootstrap.ll", ($llvmIR -join "`n"), $utf8NoBom)
& clang build/bootstrap/factorial_bootstrap.ll target/release/candle_runtime.lib -lws2_32 -lntdll -luserenv -o build/bootstrap/factorial_bootstrap.exe 2>$null
if (-not (Test-Path "build/bootstrap/factorial_bootstrap.exe")) {
    Write-Host "FAIL: clang link failed (no exe produced)" -ForegroundColor Red
    exit 1
}

# Step 4: Run and verify output
Write-Host "[4/4] Running factorial_bootstrap.exe..." -ForegroundColor Yellow
$output = & build/bootstrap/factorial_bootstrap.exe 2>&1
$trimmed = ($output | Out-String).Trim()
if ($trimmed -ne "120") {
    Write-Host "FAIL: Expected '120', got '$trimmed'" -ForegroundColor Red
    exit 1
}

Write-Host ""
Write-Host "=== ALL PASSED ===" -ForegroundColor Green
Write-Host "Bootstrap codegen correctly compiled factorial -> output: 120"
exit 0
