# Stage 1 Bootstrap Compiler Pipeline
# Chains: source.candle -> lexer -> parser -> semantic -> cir -> codegen -> LLVM IR -> executable
param(
    [Parameter(Mandatory=$true)][string]$Source,
    [string]$Output = "",
    [switch]$EmitIR
)

$ErrorActionPreference = "Continue"
$projectRoot = Split-Path -Parent $PSScriptRoot

$stageDir = "$projectRoot\bootstrap"
$buildDir = "$projectRoot\build\bootstrap"
$toolchain = "$projectRoot\target\release\candlec.exe"
if (-not (Test-Path $toolchain)) { $toolchain = "$projectRoot\target\debug\candlec.exe" }

if (-not (Test-Path $buildDir)) { New-Item -ItemType Directory -Path $buildDir -Force | Out-Null }

$sourceName = [System.IO.Path]::GetFileNameWithoutExtension($Source)

Write-Host "=== Stage 1 Bootstrap Compiler ===" -ForegroundColor Cyan
Write-Host "Source: $Source" -ForegroundColor Yellow

# Step 1: Build all bootstrap stages with Stage 0 compiler
Write-Host "[1/5] Compiling bootstrap stages..." -ForegroundColor Yellow
$stages = @(
    @{Name="lexer";    Src="$stageDir\lexer\lexer.candle";       Exe="$buildDir\lexer.exe"},
    @{Name="parser";   Src="$stageDir\parser\parser.candle";     Exe="$buildDir\parser.exe"},
    @{Name="semantic"; Src="$stageDir\semantic\semantic.candle"; Exe="$buildDir\semantic.exe"},
    @{Name="cir";      Src="$stageDir\cir\cir.candle";           Exe="$buildDir\cir.exe"},
    @{Name="codegen";  Src="$stageDir\codegen\codegen.candle";   Exe="$buildDir\codegen.exe"}
)

foreach ($stage in $stages) {
    Write-Host "  Building $($stage.Name)..." -ForegroundColor Gray
    & $toolchain build $stage.Src -o $stage.Exe 2>$null
    if (-not (Test-Path $stage.Exe)) {
        Write-Host "  FAILED to build $($stage.Name)!" -ForegroundColor Red
        exit 1
    }
}

# Step 2: Lexer -> token dump
Write-Host "[2/5] Lexing..." -ForegroundColor Yellow
$sourceText = Get-Content $Source -Raw -Encoding UTF8
[System.IO.File]::WriteAllText("$buildDir\source.txt", $sourceText, (New-Object System.Text.UTF8Encoding $false))
& $buildDir\lexer.exe 2>$null | Out-File -FilePath "$buildDir\tokens.txt" -Encoding ascii
if ($LASTEXITCODE -ne 0) {
    Write-Host "  Lexer failed!" -ForegroundColor Red
    exit 1
}

# Step 3: Parser -> AST dump
Write-Host "[3/5] Parsing..." -ForegroundColor Yellow
& $buildDir\parser.exe 2>$null | Out-File -FilePath "$buildDir\ast.txt" -Encoding ascii

# Step 4: Semantic + CIR -> CIR stable dump
Write-Host "[4/5] Semantic analysis + CIR lowering..." -ForegroundColor Yellow
& $buildDir\semantic.exe 2>$null | Out-File -FilePath "$buildDir\typed_ast.txt" -Encoding ascii
& $buildDir\cir.exe 2>$null | Out-File -FilePath "$buildDir\cir_dump.txt" -Encoding ascii

# Check for diagnostics
$cirDump = Get-Content "$buildDir\cir_dump.txt" -Raw
if ($cirDump -match "D\|") {
    Write-Host "  WARNING: CIR diagnostics detected:" -ForegroundColor Yellow
    Select-String -Path "$buildDir\cir_dump.txt" -Pattern "^D\|" | ForEach-Object { Write-Host "    $_" -ForegroundColor Yellow }
}

# Step 5: Codegen -> LLVM IR -> executable
Write-Host "[5/5] Codegen + linking..." -ForegroundColor Yellow
$llvmIR = & $buildDir\codegen.exe 2>$null
if (-not $llvmIR) {
    Write-Host "  Codegen failed!" -ForegroundColor Red
    exit 1
}

if ($EmitIR) {
    Write-Output $llvmIR
    exit 0
}

$llvmIR | Out-File -FilePath "$buildDir\$sourceName.ll" -Encoding ascii

# Link with clang
if ($Output -eq "") { $Output = "$buildDir\$sourceName.exe" }
& clang "$buildDir\$sourceName.ll" "$projectRoot\target\release\candle_runtime.lib" -lws2_32 -lntdll -luserenv -o $Output 2>$null
if (-not (Test-Path $Output)) {
    Write-Host "  Link failed!" -ForegroundColor Red
    exit 1
}

Write-Host "  Output: $Output" -ForegroundColor Green

# Step 6: Run if requested
Write-Host ""
Write-Host "=== SUCCESS ===" -ForegroundColor Green
