param(
    [switch]$Release
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $profile = if ($Release) { '--release' } else { '--debug' }
    cargo build -q -p candle-cli --bin candlec
    if ($LASTEXITCODE -ne 0) { throw 'failed to build candlec' }

    $compiler = if ($Release) {
        Join-Path $root 'target/release/candlec.exe'
    } else {
        Join-Path $root 'target/debug/candlec.exe'
    }
    $outputDir = Join-Path $root 'build/e2e'
    New-Item -ItemType Directory -Force $outputDir | Out-Null

    $cases = @(
        @{ Source = 'examples/factorial.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/continue_control.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/continue_parallel_for.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/native_types.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/gc_strings.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/classes.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/generics.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/prelude_type.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/string_api.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/list_api.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/list_index.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/list_object.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/list_literal.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/list_unbox.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/iterator_api.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/set_api.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/map_api.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/map_literal.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/call_binding.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/callable_object.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/typedef_api.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/lambda_function.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/lambda_capture.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/local_function.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/local_recursive.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/mutable_capture.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/shared_capture.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/dynamic_dispatch.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/interface_dispatch.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/super_method.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/super_constructor.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_basic.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_cross_function.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_typed.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_final_return.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_final_break.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_null_assert.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_collections.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/static_method.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/static_fields.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/visibility.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/const_evaluation.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_integer_division.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/reflect_extensions.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/deprecated_warnings.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/operator_overloading.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/index_operator_overloading.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/bitwise_operators.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/null_operators.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/safe_method_call.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/safe_index.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_signals.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_reduction.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_gc_stress.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_runtime_typed.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/async_exceptions.candle'; ExpectedExit = 42 },
        @{ Source = 'examples/async_stream.candle'; ExpectedExit = 42 },
        @{ Source = 'examples/continue_await_for.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/future_delayed.candle'; ExpectedExit = 42 },
        @{ Source = 'examples/http_client.candle'; ExpectedExit = 42; HttpServer = $true },
        @{ Source = 'examples/object_api.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/string_iterator.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/collection_views.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/io_file.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/io_file_mode.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/io_stateful.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/io_lines_seek.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/io_binary.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/io_file_modes.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/io_file_complete.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/io_file_exceptions.candle'; ExpectedExit = 0 }
    )

    foreach ($case in $cases) {
        $source = $case.Source
        $name = [IO.Path]::GetFileNameWithoutExtension($source)
        $executable = Join-Path $outputDir "$name.exe"
        & $compiler build $source $profile -o $executable
        if ($LASTEXITCODE -ne 0) { throw "native build failed: $source" }

        $interpretedFile = Join-Path $outputDir "$name.interpreter.txt"
        $nativeFile = Join-Path $outputDir "$name.native.txt"
        [IO.File]::WriteAllText($interpretedFile, '')
        [IO.File]::WriteAllText($nativeFile, '')
        $httpServer = $null
        if ($case.HttpServer) {
            $httpServer = Start-Process python -ArgumentList 'scripts/http-test-server.py' -PassThru -WindowStyle Hidden
            Start-Sleep -Milliseconds 500
        }
        try {
            if (-not $case.NativeOnly) {
                & $compiler run $source --backend interpreter | Set-Content -Encoding utf8 $interpretedFile
                $interpreterExit = $LASTEXITCODE
            }
            & $executable | Set-Content -Encoding utf8 $nativeFile
            $nativeExit = $LASTEXITCODE
        }
        finally {
            if ($null -ne $httpServer -and -not $httpServer.HasExited) {
                Stop-Process -Id $httpServer.Id -Force -ErrorAction SilentlyContinue
            }
        }

        if (-not $case.NativeOnly) {
            $native = Get-Content -Raw -Encoding utf8 $nativeFile
            $interpreted = Get-Content -Raw -Encoding utf8 $interpretedFile
            if ($interpreted -ne $native) {
                throw "output mismatch for $source`n--- interpreter ---`n$interpreted`n--- native ---`n$native"
            }
            if ($interpreterExit -ne $nativeExit) {
                throw "exit-code mismatch for ${source}: interpreter=$interpreterExit native=$nativeExit"
            }
        }
        if ($nativeExit -ne $case.ExpectedExit) {
            throw "unexpected exit code for ${source}: $nativeExit"
        }
        if ($source -in @('examples/gc_strings.candle', 'examples/classes.candle', 'examples/list_api.candle', 'examples/lambda_capture.candle', 'examples/local_recursive.candle', 'examples/mutable_capture.candle', 'examples/shared_capture.candle', 'examples/super_constructor.candle', 'examples/string_iterator.candle', 'examples/collection_views.candle', 'examples/parallel_gc_stress.candle')) {
            $oldStress = $env:CANDLE_GC_STRESS
            $env:CANDLE_GC_STRESS = '1'
            try {
                $stressFile = Join-Path $outputDir "$name.stress.txt"
                & $executable | Set-Content -Encoding utf8 $stressFile
                $stressExit = $LASTEXITCODE
                $stress = Get-Content -Raw -Encoding utf8 $stressFile
                if ($stress -ne $interpreted -or $stressExit -ne $interpreterExit) {
                    throw "GC stress mismatch for $source"
                }
            }
            finally {
                $env:CANDLE_GC_STRESS = $oldStress
            }
        }
        Write-Host "PASS $source"
    }

    Write-Host 'All Candle native differential tests passed.'
}
finally {
    Pop-Location
}
