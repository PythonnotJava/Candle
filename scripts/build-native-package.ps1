# Build a package-owned static library and an optional interpreter plug-in.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$PackageRoot,
      [Parameter(Mandatory)][string]$Crate,
      [string]$Suffix = '', [string[]]$Features = @(),
      [switch]$NoDefaultFeatures, [switch]$Offline, [switch]$NativeOnly)
$ErrorActionPreference = 'Stop'
$PackageRoot = (Resolve-Path -LiteralPath $PackageRoot).Path
$target = if ($env:CARGO_TARGET_DIR) { [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR) } else { Join-Path $PackageRoot 'target' }
$bin = Join-Path $PackageRoot 'bin'
New-Item -ItemType Directory -Force -Path $bin | Out-Null
$oldRoot = $env:CANDLE_ROOT
try {
    $env:CANDLE_ROOT = Split-Path $PSScriptRoot -Parent
    $options = @('--manifest-path', "$PackageRoot/Cargo.toml", '--release','--lib','--target-dir',$target)
    if ($Offline) { $options += '--offline' }
    if (Test-Path -LiteralPath "$PackageRoot/Cargo.lock") { $options += '--locked' }
    if ($NoDefaultFeatures) { $options += '--no-default-features' }
    foreach ($mode in 'native','plugin') {
        if ($NativeOnly -and $mode -eq 'plugin') { continue }
        $kind, $ext = if ($mode -eq 'native') { 'staticlib','lib' } else { 'cdylib','dll' }
        $flags = (@($mode) + $Features) -join ','
        & cargo rustc @options --crate-type $kind --features $flags
        if ($LASTEXITCODE -ne 0) { throw "Could not build $Crate ($mode)" }
        $name = (Split-Path $PackageRoot -Leaf) + $Suffix
        Copy-Item -LiteralPath "$target/release/$Crate.$ext" -Destination "$bin/$name.$ext" -Force
    }
} finally { $env:CANDLE_ROOT = $oldRoot }
