param(
    [switch]$Release,
    [switch]$Offline,
    [string]$Compiler
)

# Windows desktop test. The native app opens its own window, exercises real
# widgets, then closes it. No simulated OS input or external URLs are needed.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$previousLib = $env:CANDLE_LIB
$previousRoot = $env:CANDLE_ROOT
$previousOffline = $env:CARGO_NET_OFFLINE
Push-Location $root
try {
    $env:CANDLE_LIB = Join-Path $root 'pkgs'
    $env:CANDLE_ROOT = $root
    if ($Offline) { $env:CARGO_NET_OFFLINE = 'true' }
    $profile = if ($Release) { 'release' } else { 'debug' }
    if (!$Compiler) {
        $buildArgs = @('build','--locked','-q','-p','candle-cli','--bin','candlec')
        if ($Release) { $buildArgs += '--release' }
        cargo @buildArgs
        if ($LASTEXITCODE -ne 0) { throw 'candlec build failed' }
        $Compiler = Join-Path $root "target/$profile/candlec.exe"
    } else {
        $Compiler = (Get-Item -LiteralPath $Compiler).FullName
        $env:CANDLE_ROOT = Split-Path -Parent (Split-Path -Parent $Compiler)
    }
    $output = Join-Path $root 'build/grandeur'
    New-Item -Path $output -ItemType Directory -Force | Out-Null
    $app = Join-Path $output 'GrandeurGallery.exe'
    $test = Join-Path $output 'GalleryRegression.exe'
    & $compiler build examples/grandeur/grandeur_gallery.candle "--$profile" -o $app
    if ($LASTEXITCODE -ne 0) { throw 'Gallery build failed' }
    & $compiler build examples/grandeur/gallery_regression.candle "--$profile" -o $test
    if ($LASTEXITCODE -ne 0) { throw 'Gallery regression build failed' }

    # Use the same resource layout for testing and distribution. Do not
    # recursively copy the build tree, which also contains diagnostics.
    $assets = @(
        'examples/example.md'
        'examples/grandeur/gallery/assets/pipeline.png'
        'examples/grandeur/gallery/assets/transport.png'
        'examples/grandeur/gallery/assets/equipment.png'
        'examples/grandeur/gallery/assets/permeation.png'
        'pkgs/grandeur/assets/grandeur-256.png'
        'examples/grandeur/assets/test_anim.gif'
        'examples/grandeur/assets/test_video.mp4'
        'examples/grandeur/assets/test_audio.wav'
        'examples/grandeur/assets/test_jpg.jpg'
    )
    $resources = Join-Path $output 'assets'
    New-Item -ItemType Directory -Path $resources -Force | Out-Null
    Copy-Item -LiteralPath $assets -Destination $resources -Force

    $log = Join-Path $output 'gallery.log'
    $err = Join-Path $output 'gallery.err'
    # The installed application must work with only Windows on its search path.
    $oldPath = $env:PATH
    try {
        $env:PATH = Join-Path $env:SystemRoot 'System32'
        $process = Start-Process -FilePath $test -WorkingDirectory $output -PassThru -WindowStyle Hidden -RedirectStandardOutput $log -RedirectStandardError $err
    } finally {
        $env:PATH = $oldPath
    }
    if (!$process.WaitForExit(60000)) {
        Stop-Process -Id $process.Id
        throw 'Gallery regression timed out'
    }
    $lines = Get-Content -LiteralPath $log -Encoding UTF8
    $lines | Where-Object { $_ -match '^(FAIL|RESULT|MARKDOWN)' } | Write-Output
    if ($process.ExitCode -ne 0 -or !($lines -match '^RESULT \d+ checks, 0 failures$')) {
        Get-Content -LiteralPath $err -Tail 25
        throw "Gallery regression failed with exit code $($process.ExitCode)"
    }

    # Resolve the inheritance chain rather than assuming a fixed widget count.
    $classes = @{}
    $sources = Get-ChildItem pkgs/grandeur/lib,pkgs/markdown/lib -Recurse -File -Filter '*.candle'
    foreach ($file in $sources) {
        foreach ($line in (Get-Content -LiteralPath $file.FullName -Encoding UTF8)) {
            if ($line -match '^\s*(?:final\s+)?class\s+(\w+)\s+inherit\s+(\w+)') {
                $classes[$Matches[1]] = $Matches[2]
            }
        }
    }
    $widgets = foreach ($name in $classes.Keys) {
        $parent = $classes[$name]
        while ($classes.ContainsKey($parent)) { $parent = $classes[$parent] }
        if ($parent -eq 'Widget') { $name }
    }
    $seen = @{}
    foreach ($line in $lines) {
        if ($line -match '^WIDGET (?:__candle_m\d+_)?(\w+)$') {
            $seen[$Matches[1]] += 1
        }
    }
    $missing = @($widgets | Where-Object { $seen[$_] -lt 2 })
    if ($missing.Count -gt 0) { throw "Missing from a gallery pass: $($missing -join ', ')" }
    Write-Output "PASS $($widgets.Count) library widgets in both gallery passes"
    if ($Release) {
        $releaseDir = Join-Path $root 'release/GrandeurGallery'
        $releaseAssets = Join-Path $releaseDir 'assets'
        New-Item -ItemType Directory -Path $releaseAssets -Force | Out-Null
        foreach ($asset in $assets) {
            Copy-Item -LiteralPath (Join-Path $resources (Split-Path -Leaf $asset)) -Destination $releaseAssets -Force
        }
        Copy-Item -LiteralPath $app -Destination $releaseDir -Force
        $app = Join-Path $releaseDir 'GrandeurGallery.exe'
    }
    Write-Output "Gallery executable: $app"
} finally {
    Pop-Location
    $env:CANDLE_LIB = $previousLib
    $env:CANDLE_ROOT = $previousRoot
    $env:CARGO_NET_OFFLINE = $previousOffline
}
