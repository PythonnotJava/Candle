# Build only the standalone launcher. No compiler or runtime artifacts are replaced.
param([switch]$Offline)
$ErrorActionPreference = 'Stop'
$Sdk = (Resolve-Path -LiteralPath "$PSScriptRoot\..\..").Path
$Manifest = Join-Path $PSScriptRoot 'Cargo.toml'
$Target = Join-Path $Sdk 'target\candle'
if (!(Test-Path -LiteralPath "$Sdk\bin\candlec.exe" -PathType Leaf)) {
    throw "Expected an installed compiler at $Sdk\bin\candlec.exe"
}
$options = @('build', '--manifest-path', $Manifest, '--target-dir', $Target, '--locked', '--release')
if ($Offline) { $options += '--offline' }
& cargo @options
if ($LASTEXITCODE -ne 0) { throw 'Failed to build candle' }
Copy-Item -LiteralPath "$Target\release\candle.exe" -Destination "$Sdk\bin\candle.exe"
Write-Host "Installed $Sdk\bin\candle.exe"
