param([switch]$Release)

$ErrorActionPreference = 'Stop'
$demo = $PSScriptRoot
$root = Split-Path -Parent (Split-Path -Parent $demo)

# Verify the Rust implementation independently before linking it into Candle.
& cargo test --manifest-path (Join-Path $demo 'rust_lib/Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'Rust ABI extension tests failed' }

# The extension itself must use Rust ABI only.
$rustSource = Get-Content (Join-Path $demo 'rust_lib/src/lib.rs') -Raw
if ($rustSource -match '(?m)^\s*pub\s+extern\s+"C"\s+fn') {
    throw 'ellipsis demo Rust extension must not contain extern "C"'
}
if ($rustSource -notmatch '(?m)^\s*pub\s+extern\s+"Rust"\s+fn') {
    throw 'ellipsis demo Rust extension must export extern "Rust" functions'
}

& "$demo/build.ps1" -Release:$Release
if ($LASTEXITCODE -ne 0) { throw 'demo build failed' }

$executable = Join-Path $demo $(if ($env:OS -eq 'Windows_NT') { 'ellipsis_demo.exe' } else { 'ellipsis_demo' })
$process = New-Object System.Diagnostics.Process
$process.StartInfo.FileName = $executable
$process.StartInfo.UseShellExecute = $false
$process.StartInfo.RedirectStandardOutput = $true
$process.StartInfo.RedirectStandardError = $true
[void]$process.Start()
$stdout = @($process.StandardOutput.ReadToEnd().TrimEnd() -split "`r?`n")
$stderr = @($process.StandardError.ReadToEnd().TrimEnd() -split "`r?`n")
$process.WaitForExit()
if ($process.ExitCode -ne 0) { throw "demo exited $($process.ExitCode)" }

$expectedStdout = @('42', '25', 'true', 'B')
$expectedStderr = @('rust_record:42')
if (Compare-Object $expectedStdout $stdout -SyncWindow 0) {
    throw "unexpected stdout: $($stdout -join ', ')"
}
if (Compare-Object $expectedStderr $stderr -SyncWindow 0) {
    throw "unexpected stderr: $($stderr -join ', ')"
}

# Interpreter cannot load a linked Rust staticlib and must fail explicitly.
$compiler = Join-Path $root 'target/debug/candlec.exe'
$interpreterOutput = Join-Path $demo 'interpreter-error.txt'
$previousErrorAction = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
& $compiler run (Join-Path $demo 'ellipsis_demo.candle') --backend interpreter *> $interpreterOutput
$interpreterExit = $LASTEXITCODE
$ErrorActionPreference = $previousErrorAction
$interpreterText = Get-Content $interpreterOutput -Raw
Remove-Item $interpreterOutput -Force
if ($interpreterExit -eq 0) {
    throw 'Interpreter unexpectedly executed an ellipsis Rust ABI function'
}
if ($interpreterText -notmatch 'available only in the native backend') {
    throw "unexpected Interpreter error: $interpreterText"
}

# A native build without --rust-lib must fail at link time with unresolved Rust symbols.
$missingOutput = Join-Path $demo $(if ($env:OS -eq 'Windows_NT') { 'missing_library.exe' } else { 'missing_library' })
$missingLog = Join-Path $demo 'missing-library.txt'
$ErrorActionPreference = 'Continue'
& $compiler build (Join-Path $demo 'ellipsis_demo.candle') --debug -o $missingOutput *> $missingLog
$missingExit = $LASTEXITCODE
$ErrorActionPreference = $previousErrorAction
if (Test-Path $missingOutput) { Remove-Item $missingOutput -Force }
Remove-Item $missingLog -Force
if ($missingExit -eq 0) {
    throw 'Native build unexpectedly succeeded without --rust-lib'
}

Write-Host 'PASS ellipsis_demo: Candle called a Rust ABI static library without a C ABI wrapper.'
