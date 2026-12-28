param(
    [switch]$KeepOutput,
    [switch]$NativeOnly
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
    $buildDir = Join-Path $root 'build/bootstrap/grammar'
    New-Item -ItemType Directory -Force $buildDir | Out-Null
    $parser = Join-Path $buildDir 'candle-parser.exe'
    $inputPath = Join-Path $root 'build/bootstrap/input.candle'

    & $compiler build 'build/bootstrap/generated/parser.candle' --release -o $parser
    if ($LASTEXITCODE -ne 0) { throw 'Stage 0 failed to compile Bootstrap Parser' }

    function Convert-CandleAstDump([string[]]$lines) {
        $result = New-Object System.Collections.Generic.List[string]
        $index = 0
        while ($index -lt $lines.Count) {
            if ($lines[$index] -match '^A\|(\d+)$' -and $index + 4 -lt $lines.Count) {
                $result.Add("A|$($Matches[1])|$($lines[$index + 1])|$($lines[$index + 2])|$($lines[$index + 3])|$($lines[$index + 4])")
                $index += 5
            } elseif ($lines[$index] -match '^D\|(.+)$' -and $index + 3 -lt $lines.Count) {
                $result.Add("D|$($Matches[1])|$($lines[$index + 1])|$($lines[$index + 2])|$($lines[$index + 3])")
                $index += 4
            } else {
                $result.Add($lines[$index])
                $index += 1
            }
        }
        return $result.ToArray()
    }

    $templates = @(Get-ChildItem (Join-Path $root 'grammar_template') -Recurse -Filter '*.candle' | Sort-Object FullName)
    if ($templates.Count -ne 46) { throw "expected 46 grammar templates, found $($templates.Count)" }

    $passed = 0
    $failures = New-Object System.Collections.Generic.List[string]
    foreach ($template in $templates) {
        $relative = $template.FullName.Substring($root.Length + 1).Replace('\', '/')
        $safeName = $relative.Replace('/', '-').Replace('.candle', '')
        [IO.File]::WriteAllText($inputPath, [IO.File]::ReadAllText($template.FullName), [Text.UTF8Encoding]::new($false))
        $nativePath = Join-Path $buildDir "$safeName.native.txt"
        $interpreterPath = Join-Path $buildDir "$safeName.interpreter.txt"
        $rustPath = Join-Path $buildDir "$safeName.rust.txt"

        $previousErrorAction = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        & $parser *> $nativePath
        $ErrorActionPreference = $previousErrorAction
        $nativeExit = $LASTEXITCODE
        if ($nativeExit -ne 0) {
            $failures.Add("$relative :: Candle Native exit $nativeExit")
            continue
        }
        $native = @(Convert-CandleAstDump @(Get-Content -Encoding utf8 $nativePath))

        if (-not $NativeOnly) {
            $previousErrorAction = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        & $compiler run 'build/bootstrap/generated/parser.candle' --backend interpreter *> $interpreterPath
        $ErrorActionPreference = $previousErrorAction
            $interpreterExit = $LASTEXITCODE
            if ($interpreterExit -ne 0) {
                $failures.Add("$relative :: Candle Interpreter exit $interpreterExit")
                continue
            }
            $interpreter = @(Convert-CandleAstDump @(Get-Content -Encoding utf8 $interpreterPath))
            if (Compare-Object $native $interpreter -SyncWindow 0) {
                $failures.Add("$relative :: Native/Interpreter dumps differ")
                continue
            }
        }

        $previousErrorAction = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        & $compiler emit ast-dump $inputPath *> $rustPath
        $ErrorActionPreference = $previousErrorAction
        $rustExit = $LASTEXITCODE
        if ($rustExit -ne 0) {
            $failures.Add("$relative :: Rust stable dump exit $rustExit")
            continue
        }
        $rust = @(Get-Content -Encoding utf8 $rustPath)
        if (Compare-Object $native $rust -SyncWindow 0) {
            $failures.Add("$relative :: Rust/Candle dumps differ")
            continue
        }

        $passed += 1
        Write-Host "PASS $relative"
        if (-not $KeepOutput) {
            $paths = @($nativePath, $rustPath)
            if (-not $NativeOnly) { $paths += $interpreterPath }
            Remove-Item $paths -Force
        }
    }

    if ($failures.Count -gt 0) {
        Write-Host "Bootstrap Parser grammar differential: $passed/46 passed; $($failures.Count) failed."
        foreach ($failure in $failures) { Write-Host "FAIL $failure" }
        exit 1
    }
    Write-Host 'Bootstrap Parser grammar differential passed (46/46, Rust+Native+Interpreter).'
}
finally {
    Pop-Location
}
