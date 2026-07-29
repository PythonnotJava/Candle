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
    $buildDir = Join-Path $root 'build/bootstrap'
    New-Item -ItemType Directory -Force $buildDir | Out-Null
    $parser = Join-Path $buildDir 'candle-parser.exe'
    $inputPath = Join-Path $buildDir 'input.candle'

    & $compiler build 'build/bootstrap/generated/parser.candle' --debug -o $parser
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

    function Invoke-Case([string]$name, [string]$source, [int]$expectedExit, [string[]]$required) {
        [IO.File]::WriteAllText($inputPath, $source, [Text.UTF8Encoding]::new($false))
        $outputPath = Join-Path $buildDir "parser-$name.txt"
        & $parser *> $outputPath
        $actualExit = $LASTEXITCODE
        if ($actualExit -ne $expectedExit) {
            throw "$name exited $actualExit; expected $expectedExit"
        }
        $nativeRaw = @(Get-Content -Encoding utf8 $outputPath)
        $lines = @(Convert-CandleAstDump $nativeRaw)
        foreach ($pattern in $required) {
            if (-not ($lines | Where-Object { $_ -eq $pattern })) {
                throw "$name did not contain expected line: $pattern"
            }
        }
        if (-not $NativeOnly) {
            $interpreterPath = Join-Path $buildDir "parser-$name.interpreter.txt"
            & $compiler run 'build/bootstrap/generated/parser.candle' --backend interpreter *> $interpreterPath
            $interpreterExit = $LASTEXITCODE
            if ($interpreterExit -ne $expectedExit) {
                throw "$name interpreter exited $interpreterExit; expected $expectedExit"
            }
            $interpreterRaw = @(Get-Content -Encoding utf8 $interpreterPath)
            $difference = Compare-Object $nativeRaw $interpreterRaw -SyncWindow 0
            if ($difference) {
                throw "$name Native and Interpreter AST dumps differ"
            }
            if (-not $KeepOutput) { Remove-Item $interpreterPath -Force }
        }
        if (-not $KeepOutput) { Remove-Item $outputPath -Force }
        $mode = if ($NativeOnly) { 'Native' } else { 'Native+Interpreter' }
        Write-Host "PASS $name ($mode)"
    }

    Invoke-Case 'main' 'int main() { return 1 + 2 * 3; }' 0 @(
        'A|0|0|0|32|',
        'A|4|17|20|29|+',
        'A|5|17|24|29|*'
    )

    Invoke-Case 'operator-methods' @'
class IndexedBox {
    int value;
    IndexedBox(this.value);
    @operator
    int __get__(int index) { return this.value + index; }
    @operator
    void __set__(int index, int value) { this.value = value - index; }
}
int main() {
    IndexedBox box = IndexedBox(40);
    box[2] = 44;
    return box[0];
}
'@ 0 @(
        'A|3|39|69|78|operator',
        'A|2|44|84|137|public:instance',
        'A|2|44|158|224|public:instance',
        'A|5|21|285|291|',
        'A|4|23|285|296|='
    )

    Invoke-Case 'functions' @'
int add(int a, int b) {
    final int sum = a + b;
    return sum;
}
int main() {
    alias result = add(20, 22);
    return result;
}
'@ 0 @(
        'A|1|1|0|71|add',
        'A|3|5|29|51|final',
        'A|4|18|106|117|'
    )

    Invoke-Case 'recovery' @'
???
int main() {
    alias value = ;
    return value
}
int recovered() { return 1; }
'@ 1 @(
        'A|1|1|61|90|recovered',
        'D|BP0003|0|2|expected function declaration',
        'D|BP0002|37|38|expected expression'
    )

    Invoke-Case 'exceptions' @'
int recover(int value) {
    try {
        throw value;
    } catch (Error error) {
        throw error;
    } catch (fallback) {
        return 0;
    } final {
        print("cleanup");
    }
}
'@ 0 @(
        'A|3|47|30|202|',
        'A|5|46|45|57|',
        'A|4|48|65|115|error',
        'A|4|48|116|160|fallback'
    )

    Invoke-Case 'invalid-try' @'
int invalid() {
    try {
        return 1;
    }
}
'@ 1 @(
        'A|3|47|21|52|',
        'D|BP0001|21|24|`try` requires `catch` or `final`'
    )

    Invoke-Case 'generators' @'
Iterator<int> values(int limit) sync* {
    yield limit;
}
'@ 0 @(
        'A|1|1|0|60|values:sync*',
        'A|3|49|45|57|'
    )

    Invoke-Case 'async' @'
Future<int> consume(Stream<int> stream) async {
    await for (int value in stream) {
        print(await source.load(value));
    }
    return await source.finish();
}
'@ 0 @(
        'A|1|1|0|173|consume:async',
        'A|3|34|53|135|async',
        'A|7|50|102|126|',
        'A|4|50|148|169|'
    )

    Invoke-Case 'parallel' @'
int execute(int limit) {
    parallel for (int index = 0; index < limit; index++) {
        print(index);
    }
    parallel {
        delay(ready) section {
            signal(ready) {
                print("done");
            }
        }
        {
            print("implicit");
        }
    }
    return 0;
}
'@ 0 @(
        'A|3|54|30|114|',
        'A|3|51|120|310|',
        'A|4|52|140|249|section',
        'A|6|53|176|238|ready',
        'A|4|52|259|303|implicit'
    )

    Invoke-Case 'declarations' @'
import std.math alias math;
typedef Callback = void Function(int);
reflect int {
    int doubled => this + this;
}
int pending() {
    ellipsis;
    return const Duration(seconds: 1);
}
export {Callback};
'@ 0 @(
        'A|1|55|0|27|std.math:all',
        'A|1|57|29|67|Callback',
        'A|1|58|69|118|reflect',
        'A|3|59|141|150|',
        'A|4|60|163|189|',
        'A|1|56|195|213|only'
    )

    $mode = if ($NativeOnly) { 'Native' } else { 'Native+Interpreter' }
    Write-Host "Bootstrap Parser acceptance passed (9/9, mode=$mode)."
}
finally {
    Pop-Location
}
