param(
    [switch]$KeepOutput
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
            } else {
                $result.Add($lines[$index])
                $index += 1
            }
        }
        return $result.ToArray()
    }

    function Invoke-DifferentialCase([string]$name, [string]$source) {
        [IO.File]::WriteAllText($inputPath, $source, [Text.UTF8Encoding]::new($false))
        $candlePath = Join-Path $buildDir "ast-$name.candle.txt"
        $interpreterPath = Join-Path $buildDir "ast-$name.interpreter.txt"
        $rustPath = Join-Path $buildDir "ast-$name.rust.txt"

        & $parser *> $candlePath
        if ($LASTEXITCODE -ne 0) { throw "$name Candle Parser Native failed" }
        $candle = @(Convert-CandleAstDump @(Get-Content -Encoding utf8 $candlePath))

        & $compiler run 'build/bootstrap/generated/parser.candle' --backend interpreter *> $interpreterPath
        if ($LASTEXITCODE -ne 0) { throw "$name Candle Parser Interpreter failed" }
        $interpreter = @(Convert-CandleAstDump @(Get-Content -Encoding utf8 $interpreterPath))
        $backendDifference = Compare-Object $candle $interpreter -SyncWindow 0
        if ($backendDifference) { throw "$name Candle Parser Native/Interpreter dumps differ" }

        & $compiler emit ast-dump $inputPath *> $rustPath
        if ($LASTEXITCODE -ne 0) { throw "$name Rust Parser failed" }
        $rust = @(Get-Content -Encoding utf8 $rustPath)

        $difference = Compare-Object $candle $rust -SyncWindow 0
        if ($difference) {
            Write-Host "Candle dump: $candlePath"
            Write-Host "Rust dump:   $rustPath"
            $difference | Format-Table | Out-Host
            throw "$name Rust/Candle AST dumps differ"
        }
        if (-not $KeepOutput) {
            Remove-Item $candlePath, $interpreterPath, $rustPath -Force
        }
        Write-Host "PASS $name (Rust=Candle Native=Candle Interpreter)"
    }

    Invoke-DifferentialCase 'expressions-declarations' @'
int calculate(int a, int b) {
    final int scale = 2;
    const offset = 1;
    int mutable = (a + b) * scale;
    alias result = calculate(mutable, -offset);
    return result;
}
'@

    Invoke-DifferentialCase 'factorial' ([IO.File]::ReadAllText((Join-Path $root 'examples/factorial.candle')))

    Invoke-DifferentialCase 'stage1-assignments' @'
int assignments(int value) {
    value = 1;
    value += 2;
    value -= 3;
    value *= 4;
    value /= 5;
    value %= 6;
    value &= 7;
    value |= 8;
    value ^= 9;
    value <<= 1;
    value >>= 1;
    value >>>= 1;
    value ??= 0;
    return value;
}
'@

    Invoke-DifferentialCase 'stage1-control-flow' @'
int update(int value) {
    alias items = source.load();
    items[0] += value;
    for (int index = 0; index < 10; index++) {
        if (items[index] == value) {
            break;
        } else if (index > 5) {
            items[index] = source.next(index);
        } else {
            value--;
        }
    }
    return items[0];
}
'@

    Invoke-DifferentialCase 'stage1-for-optional-clauses' @'
int loops(int value) {
    for (value = 0; value < 2; value++) {
        value += 1;
    }
    for (; value < 4;) {
        value++;
    }
    for (;;) {
        break;
    }
    return value;
}
'@

    Invoke-DifferentialCase 'stage1b-collections' @'
int collections(int value) {
    alias emptyList = [];
    alias values = [1, value, 3,];
    alias emptyMap = {};
    alias mapping = {"first": value, "second": values[0],};
    return mapping["first"];
}
'@

    Invoke-DifferentialCase 'stage1b-null-safe' @'
int nullable(int value) {
    alias member = source?.item;
    alias indexed = member?[value];
    alias fallback = indexed ?? source?.fallback ?? value;
    alias checked = fallback assert int;
    return checked > 0 ? checked : value = 1;
}
'@

    Invoke-DifferentialCase 'stage1b-foreach-when' @'
int visit(int value) {
    alias values = [1, 2, 3];
    for (int item in values) {
        when (item > value) {
            value += item;
        }
    }
    return value;
}
'@

    Invoke-DifferentialCase 'stage1b-nested-boundaries' @'
int boundaries(int index, bool first, bool second) {
    alias nested = [{"items": [1, 2,],},];
    alias chained = source?.groups?[index]?.items?[0];
    alias selected = first ? nested : second ? chained : [];
    return selected[0];
}
'@

    Invoke-DifferentialCase 'stage1c-functions' @'
int transform<T>(List<List<int>?>? values) async {
    return 0;
}
int configure({required int count, String? label = null,}) {
    return count;
}
int square(int value) => value * value;
'@

    Invoke-DifferentialCase 'stage1c-named-lambda' @'
int invoke(int value) {
    alias callback = lambda(int item) => item + value;
    alias blockCallback = lambda(int item) { return item * value; };
    return execute(callback, count: value, fallback: blockCallback);
}
'@

    Invoke-DifferentialCase 'stage1c-formatted-string' @'
String describe(String name, int value) {
    return f"name={{literal}} {name}, value={value + 1}";
}
'@

    Invoke-DifferentialCase 'stage2a-class-fields' @'
class Value {
    int number;
    final String name = "value";
    private static const int limit = 10;
    @deprecated("old") int doubled => number * 2;
}
'@

    Invoke-DifferentialCase 'stage2a-constructors' @'
class Point {
    final int x;
    final int y;
    Point(this.x, this.y);
    private Point.origin(int value, this.y) {
        x = value;
    }
}
'@

    Invoke-DifferentialCase 'stage2a-inheritance' @'
ellipsis class Named {
    String label();
}
class Base {
    final String name;
    Base(this.name);
}
final class Child inherit Base implement Named {
    Child(String name) : super(name);
    @override String label() => this.name;
}
'@

    Invoke-DifferentialCase 'stage2a-methods' @'
class Box<T> {
    final T value;
    Box(this.value);
    static int count() => 1;
    @override T getValue() { return this.value; }
}
'@

    Invoke-DifferentialCase 'stage2a-type-apply' @'
int genericCalls(int value, int limit) {
    alias values = List<int>();
    alias mapping = Map<String, List<int>>();
    if (value < limit) {
        values.add(value);
    }
    return values[0];
}
'@

    Invoke-DifferentialCase 'stage2b-exceptions' @'
int recover(int value) {
    try {
        if (value < 0) {
            throw Error("negative");
        }
        return value;
    } catch (RangeError error) {
        throw error;
    } catch (error) {
        return 0;
    } final {
        print("cleanup");
    }
}
'@

    Invoke-DifferentialCase 'stage2c-sync-generators' @'
Iterator<int> values(int limit) sync* {
    for (int value = 0; value < limit; value++) {
        yield value;
    }
}
int consume(int limit) {
    alias factory = lambda(int start) sync* {
        yield start;
        yield start + 1;
    };
    return limit;
}
'@

    Invoke-DifferentialCase 'stage2d-async-streams' @'
Future<int> load(int value) async {
    alias result = await source.load(value);
    return result;
}
Stream<int> values(int limit) async* {
    yield await source.next(limit);
}
Future<int> consume(Stream<int> stream) async {
    await for (int value in stream) {
        print(value);
    }
    alias callback = lambda(int value) async => await source.load(value);
    alias producer = lambda(int value) async* {
        yield await source.next(value);
    };
    return 0;
}
'@

    Invoke-DifferentialCase 'stage2e-parallel' @'
int execute(int limit) {
    parallel for (int index = 0; index < limit; index++) {
        print(index);
    }
    parallel {
        delay(ready, loaded) section {
            print("consumer");
        }
        section {
            signal(ready) {
                print("published");
            }
        }
        {
            signal(loaded) {
                print("implicit");
            }
        }
    }
    return 0;
}
'@

    Invoke-DifferentialCase 'stage3a-declarations-modules' @'
import std.math alias math;
import std.random export Random, seed;
import std.io except File;
typedef VoidCallback = void Function();
typedef Mapper = Function(int, String);
reflect int {
    int squared() => this * this;
    int doubled => this + this;
}
int pending() {
    ellipsis;
    alias duration = const Duration(seconds: 1);
    return 0;
}
export {VoidCallback, Mapper};
'@

    Write-Host 'Bootstrap Parser differential acceptance passed (22/22, Rust+Native+Interpreter).'

}
finally {
    Pop-Location
}
