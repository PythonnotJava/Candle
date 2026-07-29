param(
    [int]$ExpectedCount = 45
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    python scripts/audit-syntax.py
    if ($LASTEXITCODE -ne 0) { throw 'syntax manifest audit failed' }

    cargo build -q -p candle-cli --bin candlec
    if ($LASTEXITCODE -ne 0) { throw 'failed to build candlec' }

    $compiler = Join-Path $root 'target/debug/candlec.exe'
    $files = @(Get-ChildItem (Join-Path $root 'grammar_template') -Recurse -File -Filter *.candle | Sort-Object FullName)
    if ($files.Count -ne $ExpectedCount) {
        throw "grammar template count changed: expected $ExpectedCount, found $($files.Count). Review the added/removed templates and update the regression baseline deliberately."
    }

    $failed = @()
    foreach ($file in $files) {
        $output = & $compiler emit ast $file.FullName 2>&1
        if ($LASTEXITCODE -ne 0) {
            $relative = [IO.Path]::GetRelativePath($root, $file.FullName)
            $failed += "${relative}:`n$($output -join "`n")"
        }
    }
    if ($failed.Count -ne 0) {
        throw "grammar template parse failures ($($failed.Count)/$($files.Count)):`n$($failed -join "`n`n")"
    }
    Write-Host "All grammar templates parsed successfully ($($files.Count)/$ExpectedCount)."
}
finally {
    Pop-Location
}
