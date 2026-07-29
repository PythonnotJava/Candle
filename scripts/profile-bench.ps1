$sw = New-Object System.Diagnostics.Stopwatch
$sw.Start()
$result = & "$PSScriptRoot\..\target\release\candlec.exe" run "build\bootstrap\generated\cir.candle" -- "build\bootstrap\generated\cir.candle" 2>&1
$sw.Stop()
$lines = ($result | Measure-Object).Count
$first = ($result | Select-Object -First 3) -join "`n"
Write-Host "=== Output (first 3 lines / $lines total) ==="
Write-Host $first
Write-Host "=== Time: $($sw.Elapsed.TotalSeconds.ToString('0.0'))s ==="