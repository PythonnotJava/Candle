# Optional package sources. The base SDK never invokes this script.
param([switch]$Offline, [string]$PackageRoot)
$ErrorActionPreference = 'Stop'
$sdk = Split-Path -Parent $PSScriptRoot
if (!$PackageRoot) {
    $PackageRoot = ($env:CANDLE_LIB -split [IO.Path]::PathSeparator | Where-Object { $_ } | Select-Object -First 1)
}
$packages = if ($PackageRoot) { [IO.Path]::GetFullPath($PackageRoot) } else { Join-Path $sdk 'pkgs' }
$sources = @(
    @{ repo = 'pkgs'; revision = 'e8a5cdd712cceb9886bfc2d68b41d316d5425669'; names = @('cpu','image','sciple','markdown') }
    @{ repo = 'cmedia'; revision = '89b5da2e6d002099f402f7fdee5c6306c90484e6'; names = @('cmedia') }
    @{ repo = 'grandeur'; revision = 'f659d485fb8d82edf78c24891b129b3d9424ba13'; names = @('grandeur') }
)
foreach ($source in $sources) {
    $missing = @()
    foreach ($name in $source.names) {
        $dir = Join-Path $packages $name
        if (!(Test-Path -LiteralPath $dir)) {
            $missing += $name
        } elseif (!(Test-Path -LiteralPath (Join-Path $dir 'lib') -PathType Container) -or
                  ($name -ne 'markdown' -and !(Test-Path -LiteralPath (Join-Path $dir 'Cargo.toml') -PathType Leaf))) {
            throw "Incomplete package at $dir. Restore it or move it aside before retrying."
        }
    }
    if (!$missing.Count) { continue }
    if ($Offline) { throw "Missing package sources: $($missing -join ', '). Run scripts/prepare-packages.ps1 with network access first." }
    $repo = $source.repo
    $pin = $source.revision
    $cache = Join-Path $sdk "build/package-sources/$repo-$pin"
    if (!(Test-Path -LiteralPath (Join-Path $cache '.git'))) {
        git init -q $cache
        if ($LASTEXITCODE) { throw "Cannot prepare $cache" }
    }
    git -C $cache fetch --quiet --no-tags --depth=1 "https://github.com/Spiritst/$repo.git" $pin
    if ($LASTEXITCODE) { throw "Cannot download $repo at $pin" }
    git -C $cache checkout --quiet --detach $pin
    if ($LASTEXITCODE -or (git -C $cache rev-parse HEAD) -ne $pin -or (git -C $cache status --porcelain --ignored)) {
        throw "Unexpected files in $cache. Check this directory before retrying."
    }
    foreach ($name in $missing) {
        $dir = Join-Path $packages $name
        $from = if ($repo -eq 'pkgs') { Join-Path $cache $name } else { $cache }
        New-Item -ItemType Directory -Path $dir | Out-Null
        Get-ChildItem -LiteralPath $from -Force | Where-Object Name -ne '.git' | ForEach-Object {
            Copy-Item -LiteralPath $_.FullName -Destination $dir -Recurse -Force
        }
        Write-Host "Prepared $name from Spiritst/$repo@$pin"
    }
}
