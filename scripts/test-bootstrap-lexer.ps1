param(
    [switch]$Native,
    [switch]$AllMvpFiles,
    [switch]$GcStress,
    [int]$Repeat = 1,
    [switch]$Quiet
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
function Get-RelativePath([string]$Base, [string]$Target) {
    $baseUri = [Uri]((Resolve-Path $Base).Path.TrimEnd('\') + '\')
    $targetUri = [Uri](Resolve-Path $Target).Path
    return [Uri]::UnescapeDataString($baseUri.MakeRelativeUri($targetUri).ToString()).Replace('/', '\')
}
function Convert-CandleDump([string[]]$Lines) {
    $normalized = New-Object System.Collections.Generic.List[string]
    $index = 0
    while ($index -lt $Lines.Count) {
        $line = $Lines[$index]
        if ($line -match '^T\|(\d+)$' -and $index + 2 -lt $Lines.Count) {
            $normalized.Add("T|$($Matches[1])|$($Lines[$index + 1])|$($Lines[$index + 2])")
            $index += 3
        } elseif ($line -match '^D\|(.+)$' -and $index + 3 -lt $Lines.Count) {
            $normalized.Add("D|$($Matches[1])|$($Lines[$index + 1])|$($Lines[$index + 2])|$($Lines[$index + 3])")
            $index += 4
        } else {
            $normalized.Add($line)
            $index += 1
        }
    }
    return $normalized.ToArray()
}
try {
    cargo build -q -p candle-cli --bin candlec
    if ($LASTEXITCODE -ne 0) { throw 'failed to build candlec' }

    $compiler = Join-Path $root 'target/debug/candlec.exe'
    $buildDir = Join-Path $root 'build/bootstrap'
    New-Item -ItemType Directory -Force $buildDir | Out-Null
    $inputFile = Join-Path $buildDir 'input.candle'
    $rustDump = Join-Path $buildDir 'rust.tokens.txt'
    $candleDump = Join-Path $buildDir 'candle.tokens.txt'

    if ($GcStress -and -not $Native) {
        throw '-GcStress requires -Native'
    }
    if ($Repeat -lt 1) { throw '-Repeat must be at least 1' }

    if ($Native) {
        $bootstrapExecutable = Join-Path $buildDir 'candle-lexer.exe'
        & $compiler build 'bootstrap/lexer/main.candle' --debug -o $bootstrapExecutable
        if ($LASTEXITCODE -ne 0) { throw 'failed to build Bootstrap Lexer' }
    }

    $inlineDir = Join-Path $buildDir 'cases'
    New-Item -ItemType Directory -Force $inlineDir | Out-Null
    $quote = [char]34
    $apostrophe = [char]39
    $cases = @(
        @{ Name = 'keywords'; Source = 'alias assert async await break catch class const continue delay ellipsis else except export false final for Function if implement import in inherit lambda null parallel private public reflect required return section signal static super sync this throw true try typedef when yield' },
        @{ Name = 'numbers'; Source = 'alias a = 10; alias b = 1_000; alias c = 3.14;' },
        @{ Name = 'operators'; Source = '(){}[],.:;@ ? ?? ??= ?. ?[ + ++ += - -- -= -> * *= / /= % %= ! != = == => < <= << <<= > >= >> >>= >>> >>>= & && &= | || |= ^ ^= ~' },
        @{ Name = 'comments'; Source = "// hidden`n/// visible`nalias value = 1;" },
        @{ Name = 'error-recovery'; Source = 'alias value = `; return value;' },
        @{ Name = 'quoted'; Source = ('String a = ' + $quote + 'hello\n' + $quote + '; char b = ' + $apostrophe + 'x' + $apostrophe + '; String c = r' + $quote + 'raw\n' + $quote + '; String d = f' + $quote + 'value: {1 + 2}' + $quote + ';') }
    )
    foreach ($case in $cases) {
        $path = Join-Path $inlineDir "$($case.Name).candle"
        [IO.File]::WriteAllText($path, $case.Source, [Text.UTF8Encoding]::new($false))
    }

    $files = @(Get-ChildItem $inlineDir -File -Filter *.candle | Sort-Object FullName)
    if ($AllMvpFiles) {
        $files += @(Get-ChildItem (Join-Path $root 'grammar_template') -Recurse -File -Filter *.candle | Sort-Object FullName)
        $files += @(Get-ChildItem (Join-Path $root 'examples') -File -Filter *.candle | Sort-Object FullName)
    }

    $failed = @()
    foreach ($file in $files) {
        Copy-Item $file.FullName $inputFile -Force
        & $compiler emit token-dump $inputFile | Set-Content -Encoding utf8 $rustDump
        if ($LASTEXITCODE -ne 0) { throw "Rust token dump failed: $($file.FullName)" }

        $rust = @(Get-Content -Encoding utf8 $rustDump)
        for ($iteration = 1; $iteration -le $Repeat; $iteration++) {
            if ($Native) {
                $oldStress = $env:CANDLE_GC_STRESS
                if ($GcStress) { $env:CANDLE_GC_STRESS = '1' }
                try {
                    & $bootstrapExecutable | Set-Content -Encoding utf8 $candleDump
                }
                finally {
                    $env:CANDLE_GC_STRESS = $oldStress
                }
            } else {
                & $compiler run 'bootstrap/lexer/main.candle' --backend interpreter | Set-Content -Encoding utf8 $candleDump
            }
            if ($LASTEXITCODE -ne 0) { throw "Candle Lexer failed: $($file.FullName)" }

            $candle = @(Convert-CandleDump @(Get-Content -Encoding utf8 $candleDump))
            $difference = Compare-Object $rust $candle -SyncWindow 0
            if ($difference) {
                $relative = Get-RelativePath $root $file.FullName
                $failed += "$relative (iteration $iteration)"
                if (-not $Quiet) {
                    Write-Host "FAIL $relative iteration=$iteration"
                    $difference | Select-Object -First 12 | Format-Table | Out-String | Write-Host
                }
                break
            }
        }
        if (-not $Quiet -and -not ($failed | Where-Object { $_ -like "$(Get-RelativePath $root $file.FullName)*" })) {
            Write-Host "PASS $(Get-RelativePath $root $file.FullName) x$Repeat"
        }
    }

    if ($failed.Count -ne 0) {
        throw "Bootstrap Lexer differential failures ($($failed.Count)/$($files.Count)):`n$($failed -join "`n")"
    }
    $mode = if ($Native) { if ($GcStress) { 'native-gc-stress' } else { 'native' } } else { 'interpreter' }
    Write-Host "Bootstrap Lexer differential tests passed ($($files.Count)/$($files.Count), mode=$mode, repeat=$Repeat)."
}
finally {
    Pop-Location
}
