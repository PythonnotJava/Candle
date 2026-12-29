param(
    [switch]$Release,
    [switch]$Offline,
    [switch]$WithScip
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$oldCargoOffline = $env:CARGO_NET_OFFLINE
$oldLoopback = $env:CANDLE_TEST_LOOPBACK
# Public checkouts keep their self-contained tests next to the standard modules.
if (-not (Test-Path -LiteralPath (Join-Path $root 'examples/factorial.candle'))) {
    if ($WithScip) { throw 'SCIP integration requires the external development fixtures.' }
    Write-Output 'Running the public SDK suites for native and interpreted programs.'
    & (Join-Path $PSScriptRoot 'install-sdk.ps1') -Offline:$Offline
    if ($LASTEXITCODE -ne 0) { throw 'SDK installation failed' }
    foreach ($suite in @('test-data-formats.py', 'test-zlib.py', 'test-wasm.py')) {
        & python -X utf8 (Join-Path $PSScriptRoot $suite)
        if ($LASTEXITCODE -ne 0) { throw "$suite failed" }
    }
    return
}
Push-Location $root
try {
    if ($Offline) { $env:CARGO_NET_OFFLINE = 'true' }
    $env:CANDLE_TEST_LOOPBACK = '1'
    $profile = if ($Release) { '--release' } else { '--debug' }
    $compilerArgs = @('build', '-q', '-p', 'candle-cli', '--bin', 'candlec')
    if ($Release) { $compilerArgs += '--release' }
    cargo @compilerArgs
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
        @{ Source = 'examples/cli_regression.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/operator_arithmetic.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/operator_protocols.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/sciple_modules.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/documentation.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/xml_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/xml_stream.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/xml_regression.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/skill_parser_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/skill_parser_regression.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/svg_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/svg_regression.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/csv_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/csv_regression.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/yaml_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/yaml_regression.candle'; ExpectedExit = 0 },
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
        @{ Source = 'examples/stdlib_parallel.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/socket_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/websocket_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/cpu_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/panum_basic.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/panum_bootstrap_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/panum_signal.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/panum_random.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/panum_demo.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/panum_regression.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/panum_stats.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/panum_linalg.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/high_math_calculus.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/high_math_ode.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/high_math_fem.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/high_math_pde.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/high_math_matrix.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_signals.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_signal_graph.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_handles.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_section_capture.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_section_exception.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_double.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_reduction_ops.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_agent_tools.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/static_fields_mutation.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/stdlib_math.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/stdlib_strings.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/stdlib_collections.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/stdlib_conversion.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/markdown_regression.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/grandeur_stream_regression.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/grandeur_redraw_regression.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/keyed_reuse.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/container_reference.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_reduction.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/parallel_gc_stress.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/exceptions_runtime_typed.candle'; ExpectedExit = 0 },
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
        @{ Source = 'examples/io_file_exceptions.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/function_values.candle'; ExpectedExit = 0 },
        @{ Source = 'examples/stdlib_agent.candle'; ExpectedExit = 0; HttpServer = $true }
        @{ Source = 'examples/stdlib_caps.candle'; ExpectedExit = 0; HttpServer = $true }
        @{ Source = 'examples/generic_inference.candle'; ExpectedExit = 0 }
        @{ Source = 'examples/nested_generics.candle'; ExpectedExit = 0 }
    )

    if ($WithScip) {
        $cases += @{ Source = 'examples/sciple_demo.candle'; ExpectedExit = 0 }
        $cases += @{ Source = 'examples/sciple_nonlinear.candle'; ExpectedExit = 0 }
        $cases += @{ Source = 'examples/sciple_minlp.candle'; ExpectedExit = 0 }
        $cases += @{ Source = 'examples/sciple_params.candle'; ExpectedExit = 0 }
        $cases += @{ Source = 'examples/sciple_symbolic.candle'; ExpectedExit = 0 }
    }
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
            if ($httpServer.HasExited) { throw 'loopback HTTP test server failed to start' }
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
            # Publication releases both dependents. Either may print first.
            if ($source -eq 'examples/parallel_signals.candle') {
                $order = '^producer\r?\npublished\r?\n(consumer\r?\nobserver|observer\r?\nconsumer)\r?\ndone\r?\n?$'
                if ($native -cnotmatch $order -or $interpreted -cnotmatch $order) {
                    throw "parallel signal order mismatch: $native / $interpreted"
                }
            } elseif ($interpreted -cne $native) {
                throw "output mismatch for $source`n--- interpreter ---`n$interpreted`n--- native ---`n$native"
            }
            if ($interpreterExit -ne $nativeExit) {
                throw "exit-code mismatch for ${source}: interpreter=$interpreterExit native=$nativeExit"
            }
        }
        if ($nativeExit -ne $case.ExpectedExit) {
            throw "unexpected exit code for ${source}: $nativeExit"
        }
        if ($source -in @(
            'examples/panum_basic.candle',
            'examples/panum_bootstrap_demo.candle',
            'examples/panum_signal.candle',
            'examples/parallel_handles.candle',
            'examples/parallel_signal_graph.candle',
            'examples/panum_random.candle',
            'examples/stdlib_parallel.candle',
            'examples/socket_demo.candle',
            'examples/websocket_demo.candle',
            'examples/cpu_demo.candle',
            'examples/sciple_demo.candle',
            'examples/sciple_nonlinear.candle',
            'examples/sciple_minlp.candle',
            'examples/sciple_params.candle',
            'examples/sciple_symbolic.candle',
            'examples/cli_regression.candle',
            'examples/operator_arithmetic.candle',
            'examples/operator_protocols.candle',
            'examples/sciple_modules.candle',
            'examples/documentation.candle',
            'examples/xml_demo.candle',
            'examples/xml_stream.candle',
            'examples/xml_regression.candle',
            'examples/panum_demo.candle',
            'examples/panum_regression.candle',
            'examples/panum_stats.candle',
            'examples/panum_linalg.candle',
            'examples/high_math_calculus.candle',
            'examples/high_math_ode.candle',
            'examples/high_math_fem.candle',
            'examples/high_math_pde.candle',
            'examples/high_math_matrix.candle',
            'examples/parallel_section_exception.candle',
            'examples/parallel_double.candle',
            'examples/stdlib_conversion.candle',
            'examples/stdlib_strings.candle',
            'examples/stdlib_collections.candle',
            'examples/gc_strings.candle',
            'examples/classes.candle',
            'examples/list_api.candle',
            'examples/lambda_capture.candle',
            'examples/local_recursive.candle',
            'examples/mutable_capture.candle',
            'examples/shared_capture.candle',
            'examples/super_constructor.candle',
            'examples/string_iterator.candle',
            'examples/collection_views.candle',
            'examples/parallel_gc_stress.candle'
        )) {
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

    $asyncArgs = @('scripts/test-async.py', '--compiler', $compiler)
    if (!$Release) { $asyncArgs += '--debug' }
    & python @asyncArgs
    if ($LASTEXITCODE -ne 0) { throw 'async/await tests failed' }
    $netArgs = @('scripts/test-network.py', '--bin-dir', $outputDir)
    if (!$Release) { $netArgs += '--debug' }
    if ($Offline) { $netArgs += '--offline' }
    & python @netArgs
    if ($LASTEXITCODE -ne 0) { throw 'network loopback tests failed' }
    $cliArgs = @('scripts/test-cli.py', '--bin-dir', $outputDir)
    if (!$Release) { $cliArgs += '--debug' }
    if ($Offline) { $cliArgs += '--offline' }
    if ($WithScip) { $cliArgs += '--with-scip' }
    & python @cliArgs
    if ($LASTEXITCODE -ne 0) { throw 'command-line tests failed' }
    $mcpArgs = @('scripts/test-mcp.py', '--bin-dir', $outputDir)
    if (!$Release) { $mcpArgs += '--debug' }
    if ($Offline) { $mcpArgs += '--offline' }
    if ($WithScip) { $mcpArgs += '--with-scip' }
    & python @mcpArgs
    if ($LASTEXITCODE -ne 0) { throw 'MCP tools tests failed' }
    Write-Host 'All Candle native differential tests passed.'
}
finally {
    $env:CANDLE_TEST_LOOPBACK = $oldLoopback
    $env:CARGO_NET_OFFLINE = $oldCargoOffline
    Pop-Location
}
