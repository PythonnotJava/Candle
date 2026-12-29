# Build the Windows SDK from the current checkout. Keep Cargo artifacts and
# compiler debug symbols in target, separate from the installed tools.
param([switch]$Offline)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root 'target'
$release = Join-Path $target 'release'
$bin = Join-Path $root 'bin'
Push-Location $root
try {
    $options = @('build', '--release', '--locked', '--target-dir', $target,
        '-p', 'candle-cli', '-p', 'candle-runtime', '-p', 'candle-runtime-wasm')
    if ($Offline) { $options += '--offline' }
    & cargo @options
    if ($LASTEXITCODE -ne 0) { throw 'Candle SDK build failed' }

    $files = @('candlec.exe', 'candle_runtime.lib', 'candle_runtime_wasm.lib')
    $gui = Join-Path $root 'pkgs/grandeur/Cargo.toml'
    if (Test-Path -LiteralPath $gui) {
        $guiOptions = @('build', '--manifest-path', $gui, '--target-dir', $target, '--release', '--locked')
        if ($Offline) { $guiOptions += '--offline' }
        & cargo @guiOptions
        if ($LASTEXITCODE -ne 0) { throw 'Grandeur build failed' }
        $files += 'grandeur.lib'
    }
    $resource = Join-Path $release 'grandeur-icon.res'
    if ((Test-Path -LiteralPath $gui) -and (Get-Command llvm-rc -ErrorAction SilentlyContinue)) {
        Push-Location (Join-Path $root 'pkgs/grandeur/assets')
        try {
            & llvm-rc /fo $resource grandeur.rc
            if ($LASTEXITCODE -ne 0) { throw 'Grandeur icon compilation failed' }
        } finally {
            Pop-Location
        }
        $files += 'grandeur-icon.res'
    }

    $version = & (Join-Path $release 'candlec.exe') --version
    if ($LASTEXITCODE -ne 0) { throw 'Cannot start the new compiler' }
    $sources = foreach ($file in $files) {
        (Get-Item -LiteralPath (Join-Path $release $file)).FullName
    }
    New-Item -ItemType Directory -Force -Path $bin | Out-Null
    Copy-Item -LiteralPath $sources -Destination $bin -Force
    $installed = & (Join-Path $bin 'candlec.exe') --version
    if ($LASTEXITCODE -ne 0 -or $installed -ne $version) {
        throw 'Installed compiler version mismatch'
    }
    Write-Output "Installed $installed in $bin"
} finally {
    Pop-Location
}
