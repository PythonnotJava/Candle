param(
    [int]$MaxSeconds = 30,
    [switch]$KeepOutput
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    python scripts/sync-bootstrap-stages.py parser
    if ($LASTEXITCODE -ne 0) { throw 'failed to generate Bootstrap Parser build input' }

    cargo build -q -p candle-cli --bin candlec
    if ($LASTEXITCODE -ne 0) { throw 'failed to build Stage 0 candlec' }

    $compiler = Join-Path $root 'target/debug/candlec.exe'
    $buildDir = Join-Path $root 'build/bootstrap'
    New-Item -ItemType Directory -Force $buildDir | Out-Null
    $sourcePath = Join-Path $root 'build/bootstrap/generated/parser.candle'
    $probeSource = Join-Path $buildDir 'parser-self-parse.candle'
    $probeExe = Join-Path $buildDir 'parser-self-parse.exe'
    $inputPath = Join-Path $buildDir 'input.candle'

    $source = [IO.File]::ReadAllText($sourcePath)
    $mainOffset = $source.LastIndexOf("`nint main() {") + 1
    if ($mainOffset -le 0) { throw 'could not locate Bootstrap Parser main entry' }
    $probeMain = @'
int main() {
    String source = File("build/bootstrap/input.candle").read();
    LexResult lexed = BootstrapLexer(source).run();
    if (lexed.diagnostics.length > 0) { return 100; }
    ParseResult parsed = BootstrapParser(source, lexed.tokens).run();
    return parsed.diagnostics.length;
}
'@
    [IO.File]::WriteAllText($probeSource, $source.Substring(0, $mainOffset) + $probeMain, [Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText($inputPath, $source, [Text.UTF8Encoding]::new($false))

    & $compiler build $probeSource --release -o $probeExe | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'failed to compile self-parse probe' }

    $watch = [Diagnostics.Stopwatch]::StartNew()
    & $probeExe | Out-Null
    $probeExit = $LASTEXITCODE
    $watch.Stop()
    if ($probeExit -ne 0) {
        throw "Bootstrap Parser self-parse reported $probeExit diagnostic(s)"
    }
    if ($watch.Elapsed.TotalSeconds -gt $MaxSeconds) {
        throw "Bootstrap Parser self-parse took $([math]::Round($watch.Elapsed.TotalSeconds, 2))s; limit is ${MaxSeconds}s"
    }
    Write-Host "PASS Bootstrap Parser self-parse ($([math]::Round($watch.Elapsed.TotalSeconds, 2))s <= ${MaxSeconds}s)."

    if (-not $KeepOutput) {
        Remove-Item $probeSource, $probeExe -Force -ErrorAction SilentlyContinue
    }
}
finally {
    Pop-Location
}
