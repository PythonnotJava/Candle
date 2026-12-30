# Build the Windows SDK from the current checkout. Keep Cargo artifacts and
# compiler debug symbols in target, separate from the installed tools.
param([switch]$Offline, [switch]$AudioVariants)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root 'target'
$release = Join-Path $target 'release'
$bin = Join-Path $root 'bin'
Push-Location $root
try {
    & (Join-Path $PSScriptRoot 'prepare-packages.ps1') -Offline:$Offline
    $options = @('build', '--release', '--locked', '--target-dir', $target,
        '-p', 'candle-cli', '-p', 'candle-runtime', '-p', 'candle-runtime-wasm', '-p', 'grandeur')
    if ($Offline) { $options += '--offline' }
    & cargo @options
    if ($LASTEXITCODE -ne 0) { throw 'Candle SDK build failed' }

    $files = @('candlec.exe', 'candle_runtime.lib', 'candle_runtime_wasm.lib', 'grandeur.lib')
    # Use a distinct target path. Both feature sets produce a file named grandeur.lib.
    $cpuTarget = Join-Path $target 'grandeur-cpu'
    $cpuOptions = @('build', '--release', '--locked', '--target-dir', $cpuTarget,
        '-p', 'grandeur', '--no-default-features', '--features', 'cpu-only')
    if ($Offline) { $cpuOptions += '--offline' }
    & cargo @cpuOptions
    if ($LASTEXITCODE -ne 0) { throw 'Grandeur CPU renderer build failed' }
    Copy-Item -LiteralPath (Join-Path $cpuTarget 'release/grandeur.lib') -Destination (Join-Path $release 'grandeur_cpu.lib') -Force
    $files += 'grandeur_cpu.lib'
    # Instrumented and regular runtime archives have identical Cargo names.
    # Never let an opt-in build replace either ordinary runtime.
    $profileTarget = Join-Path $target 'devtools'
    $profileOptions = @('build', '--release', '--locked', '--target-dir', $profileTarget,
        '-p', 'candle-runtime', '-p', 'candle-runtime-wasm', '--features', 'candle-runtime/devtools')
    if ($Offline) { $profileOptions += '--offline' }
    & cargo @profileOptions
    if ($LASTEXITCODE -ne 0) { throw 'DevTools runtime build failed' }
    foreach ($suffix in @('', '_wasm')) {
        $name = "candle_profile$suffix.lib"
        Copy-Item -LiteralPath (Join-Path $profileTarget "release/candle_runtime$suffix.lib") -Destination (Join-Path $release $name) -Force
        $files += $name
    }
    $resource = Join-Path $release 'grandeur-icon.res'
    if (Get-Command llvm-rc -ErrorAction SilentlyContinue) {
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
    # The small system archive is also used for non-audio applications.
    # Always refresh any existing optional portable archive on ABI changes.
    foreach ($mode in @('system', 'portable')) {
        $audioBin = Join-Path $bin "audio-$mode"
        if ($mode -eq 'portable' -and !$AudioVariants -and !(Test-Path -LiteralPath $audioBin)) { continue }
        $audioTarget = Join-Path $target "audio-$mode"
        $audioOptions = @('build', '--release', '--locked', '--target-dir', $audioTarget, '-p', 'candle-runtime')
        if ($Offline) { $audioOptions += '--offline' }
        if ($mode -eq 'system') { $audioOptions += '--no-default-features' }
        else { $audioOptions += @('--features', 'audio-portable') }
        & cargo @audioOptions
        if ($LASTEXITCODE -ne 0) { throw "Candle Media runtime build failed ($mode)" }
        New-Item -ItemType Directory -Force -Path $audioBin | Out-Null
        Copy-Item -LiteralPath (Join-Path $audioTarget 'release/candle_runtime.lib') -Destination $audioBin -Force
    }
    Copy-Item -LiteralPath $sources -Destination $bin -Force
    $installed = & (Join-Path $bin 'candlec.exe') --version
    if ($LASTEXITCODE -ne 0 -or $installed -ne $version) {
        throw 'Installed compiler version mismatch'
    }
    $oldRoot = $env:CANDLE_ROOT
    $oldLib = $env:CANDLE_LIB
    try {
        $env:CANDLE_ROOT = $root
        $env:CANDLE_LIB = Join-Path $root 'pkgs'
        & (Join-Path $bin 'candlec.exe') build (Join-Path $root 'tools/devtools/devtools.candle') --release --grandeur cpu -o (Join-Path $bin 'candle-devtools.exe')
        if ($LASTEXITCODE -ne 0) { throw 'DevTools viewer build failed' }
    } finally {
        $env:CANDLE_ROOT = $oldRoot
        $env:CANDLE_LIB = $oldLib
    }
    & (Join-Path $root 'tools/candle/build.ps1') -Offline:$Offline
    Write-Output "Installed $installed in $bin"
} finally {
    Pop-Location
}
