# Restore the sources used by the SDK build without overwriting local packages.
param([switch]$Offline)
$ErrorActionPreference = 'Stop'
$sdk = Split-Path -Parent $PSScriptRoot
$packages = Join-Path $sdk 'pkgs'
$sources = @(
    @{ repo = 'pkgs'; revision = '5434c929299a9606f035369b5812742e390b8588'; names = @('cpu','image','sciple','markdown') }
    @{ repo = 'cmedia'; revision = '68d5b70e4ccc370c4e4adea900d1cb0651455e17'; names = @('cmedia') }
    @{ repo = 'grandeur'; revision = '5c2e71f3b1091c016899d684f92267b5482e2ef0'; names = @('grandeur') }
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
