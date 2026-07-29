param([switch]$Release)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$demo = $PSScriptRoot
$isWindowsHost = $env:OS -eq 'Windows_NT'
$profile = if ($Release) { 'release' } else { 'debug' }
$profileFlag = if ($Release) { '--release' } else { '--debug' }
$libraryName = if ($isWindowsHost) { 'ellipsis_demo_rust.lib' } else { 'libellipsis_demo_rust.a' }

Push-Location $root
try {
    $rustArgs = @('build', '--manifest-path', "$demo/rust_lib/Cargo.toml")
    if ($Release) { $rustArgs += '--release' }
    & cargo @rustArgs
    if ($LASTEXITCODE -ne 0) { throw 'failed to build Rust ABI demo library' }

    cargo build -q -p candle-cli --bin candlec
    if ($LASTEXITCODE -ne 0) { throw 'failed to build candlec' }

    $library = Join-Path $demo "rust_lib/target/$profile/$libraryName"
    $outputName = if ($isWindowsHost) { 'ellipsis_demo.exe' } else { 'ellipsis_demo' }
    $output = Join-Path $demo $outputName
    & "$root/target/debug/candlec" build "$demo/ellipsis_demo.candle" $profileFlag --rust-lib $library -o $output
    if ($LASTEXITCODE -ne 0) { throw 'failed to build Candle ellipsis demo' }
    Write-Host "Built $output"
}
finally {
    Pop-Location
}
