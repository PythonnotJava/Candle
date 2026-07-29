# Pure bootstrap chain: Candle CIR -> Candle Codegen -> LLVM -> clang.
#
# The existing codegen test feeds the Rust CIR adapter's dump into Candle
# Codegen, so the Candle CIR stage was never exercised end to end. This script
# closes that gap: for each example it runs the Candle-compiled CIR stage,
# asserts its dump matches the Rust adapter byte for byte, then compiles that
# dump with the Candle-compiled Codegen stage and checks the linked executable
# produces the expected exit code.
param(
    [switch]$KeepOutput
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    python scripts/sync-bootstrap-stages.py
    if ($LASTEXITCODE -ne 0) { throw 'Bootstrap generated entries are stale' }

    cargo build -q -p candle-cli --release
    if ($LASTEXITCODE -ne 0) { throw 'failed to build Stage 0 candlec' }

    $compiler = Join-Path $root 'target/release/candlec.exe'
    $runtime = Join-Path $root 'target/release/candle_runtime.lib'
    $buildDir = Join-Path $root 'build/bootstrap'
    New-Item -ItemType Directory -Force $buildDir | Out-Null
    $inputPath = Join-Path $buildDir 'input.candle'

    $cir = Join-Path $buildDir 'pure-cir.exe'
    $codegen = Join-Path $buildDir 'pure-codegen.exe'
    & $compiler build 'build/bootstrap/generated/cir.candle' --release -o $cir
    if ($LASTEXITCODE -ne 0) { throw 'Stage 0 failed to compile Bootstrap CIR' }
    & $compiler build 'bootstrap/codegen/codegen.candle' --release -o $codegen
    if ($LASTEXITCODE -ne 0) { throw 'Stage 0 failed to compile Bootstrap Codegen' }

    function Invoke-Case([string]$name, [string]$sourcePath, [int]$expectedExit, [string[]]$expectedOutput) {
        $source = [IO.File]::ReadAllText((Join-Path $root $sourcePath))
        [IO.File]::WriteAllText($inputPath, $source, [Text.UTF8Encoding]::new($false))

        # Stage: Candle CIR. Its stable dump must equal the Rust adapter's.
        # The dumps are written as UTF-8 without a BOM because the next stage
        # reads them back as Candle source text; PowerShell's `*>` redirection
        # would produce UTF-16.
        $candleCir = Join-Path $buildDir "pure-$name.candle.cir"
        $candleLines = & $cir 2>$null
        if ($LASTEXITCODE -ne 0) { throw "$name Candle CIR exited $LASTEXITCODE" }
        [IO.File]::WriteAllLines($candleCir, $candleLines, [Text.UTF8Encoding]::new($false))

        $rustCir = Join-Path $buildDir "pure-$name.rust.cir"
        $rustLines = & $compiler emit cir-stable-dump $inputPath 2>$null
        if ($LASTEXITCODE -ne 0) { throw "$name Rust CIR adapter exited $LASTEXITCODE" }
        [IO.File]::WriteAllLines($rustCir, $rustLines, [Text.UTF8Encoding]::new($false))

        if (Compare-Object @($candleLines) @($rustLines) -SyncWindow 0) {
            throw "$name Candle and Rust CIR dumps differ"
        }

        # Stage: Candle Codegen consumes the Candle CIR dump.
        Copy-Item $candleCir $inputPath -Force
        $llvm = Join-Path $buildDir "pure-$name.ll"
        $llvmLines = & $codegen 2>$null
        if ($LASTEXITCODE -ne 0) { throw "$name Candle Codegen exited $LASTEXITCODE" }
        [IO.File]::WriteAllLines($llvm, $llvmLines, [Text.UTF8Encoding]::new($false))

        # clang writes a target-triple warning to stderr, which would abort the
        # script under 'Stop', so failures are detected from the missing output.
        $exe = Join-Path $buildDir "pure-$name.exe"
        $previousErrorAction = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        Remove-Item $exe -Force -ErrorAction SilentlyContinue
        & clang $llvm $runtime -Xlinker kernel32.lib -Xlinker ntdll.lib -Xlinker userenv.lib `
            -Xlinker ws2_32.lib -Xlinker dbghelp.lib -Xlinker /STACK:16777216 -o $exe 2>$null
        if (-not (Test-Path $exe)) {
            $ErrorActionPreference = $previousErrorAction
            throw "$name failed to link"
        }

        $actualOutput = @(& $exe)
        $actualExit = $LASTEXITCODE
        $ErrorActionPreference = $previousErrorAction
        if ($actualExit -ne $expectedExit) {
            throw "$name executable exited $actualExit; expected $expectedExit"
        }
        if (Compare-Object $actualOutput $expectedOutput -SyncWindow 0) {
            throw "$name printed [$($actualOutput -join ',')]; expected [$($expectedOutput -join ',')]"
        }

        if (-not $KeepOutput) {
            Remove-Item $candleCir, $rustCir, $llvm, $exe -Force -ErrorAction SilentlyContinue
        }
        Write-Host "PASS $name (Candle CIR = Rust CIR, Candle Codegen -> native)"
    }

    Invoke-Case 'factorial' 'examples/factorial.candle' 0 @('120')
    Invoke-Case 'classes' 'examples/classes.candle' 0 @('42')

    Write-Host 'Pure bootstrap chain passed (Candle CIR -> Candle Codegen -> native).'
}
finally {
    Pop-Location
}
