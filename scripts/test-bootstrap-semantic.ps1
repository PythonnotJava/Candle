param(
    [switch]$KeepOutput
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    python scripts/sync-bootstrap-semantic.py
    if ($LASTEXITCODE -ne 0) { throw 'Bootstrap Semantic generated entry is stale' }

    cargo build -q -p candle-cli --bin candlec
    if ($LASTEXITCODE -ne 0) { throw 'failed to build Stage 0 candlec' }
    $compiler = Join-Path $root 'target/debug/candlec.exe'
    $buildDir = Join-Path $root 'build/bootstrap'
    New-Item -ItemType Directory -Force $buildDir | Out-Null
    $semantic = Join-Path $buildDir 'candle-semantic.exe'
    $inputPath = Join-Path $buildDir 'input.candle'

    & $compiler build 'build/bootstrap/generated/semantic.candle' --release -o $semantic
    if ($LASTEXITCODE -ne 0) { throw 'Stage 0 failed to compile Bootstrap Semantic' }

    function Invoke-Case([string]$name, [string]$source, [int]$expectedExit, [string[]]$required) {
        # Byte offsets in $required are part of the frozen baseline, so the input
        # must have fixed line endings regardless of how git checked the
        # examples out (core.autocrlf) or how this script itself is stored.
        $source = $source -replace "`r`n", "`n" -replace "`n", "`r`n"
        [IO.File]::WriteAllText($inputPath, $source, [Text.UTF8Encoding]::new($false))
        $nativePath = Join-Path $buildDir "semantic-$name.native.txt"
        $interpreterPath = Join-Path $buildDir "semantic-$name.interpreter.txt"
        $rustPath = Join-Path $buildDir "semantic-$name.rust.txt"

        & $semantic *> $nativePath
        $nativeExit = $LASTEXITCODE
        if ($nativeExit -ne $expectedExit) { throw "$name Native exited $nativeExit; expected $expectedExit" }

        & $compiler run 'build/bootstrap/generated/semantic.candle' --backend interpreter *> $interpreterPath
        $interpreterExit = $LASTEXITCODE
        if ($interpreterExit -ne $expectedExit) { throw "$name Interpreter exited $interpreterExit; expected $expectedExit" }

        $previousErrorAction = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        & $compiler emit semantic-dump $inputPath *> $rustPath
        $rustExit = $LASTEXITCODE
        $ErrorActionPreference = $previousErrorAction
        if ($rustExit -ne $expectedExit) { throw "$name Rust adapter exited $rustExit; expected $expectedExit" }

        $nativeRaw = @(Get-Content -Encoding utf8 $nativePath)
        $interpreterRaw = @(Get-Content -Encoding utf8 $interpreterPath)
        if (Compare-Object $nativeRaw $interpreterRaw -SyncWindow 0) {
            throw "$name Native and Interpreter semantic dumps differ"
        }
        # Bootstrap Semantic emits one record per line, matching the stable dump
        # protocol directly, so no line folding is needed.
        $lines = $nativeRaw
        $rust = @(Get-Content -Encoding utf8 $rustPath)
        if (Compare-Object $lines $rust -SyncWindow 0) {
            throw "$name Rust/Candle semantic dumps differ"
        }
        foreach ($pattern in $required) {
            if (-not ($lines | Where-Object { $_ -eq $pattern })) {
                throw "$name did not contain expected line: $pattern"
            }
        }
        if (-not $KeepOutput) { Remove-Item $nativePath, $interpreterPath, $rustPath -Force }
        Write-Host "PASS $name (Rust=Native=Interpreter)"
    }

    Invoke-Case 'factorial' ([IO.File]::ReadAllText((Join-Path $root 'examples/factorial.candle'))) 0 @(
        'Y|1|1|int',
        'S|0|3|0|0|print|6|0',
        'S|1|3|0|0|ord|1|0',
        'S|2|3|0|0|chr|4|0',
        'S|3|0|0|122|factorial|1|0',
        'S|4|0|126|210|main|1|0'
    )

    Invoke-Case 'signatures-error' @'
void main(int value) { return; }
int main() { return 0; }
'@ 1 @(
        'D|BS0002|34|58|duplicate function `main`',
        'D|BS0015|0|32|main must have signature `int main()`'
    )

    Invoke-Case 'body-errors' @'
int bad(int value) {
    final int fixed = value;
    fixed = 1;
    missing = 2;
    if (value) { return true; }
    return value;
}
int main() { return bad(1); }
'@ 1 @(
        'D|BS0005|56|61|cannot assign to immutable `fixed`',
        'D|BS0004|72|79|undefined name `missing`',
        'D|BS0011|94|99|condition must have type bool',
        'D|BS0013|103|115|return type does not match function result'
    )

    Invoke-Case 'control-flow' @'
int count(int limit) {
    int result = 0;
    for (int index = 0; index < limit; index++) {
        if (index == 2) { break; }
        result = result + index;
    }
    return result;
}
int main() { return count(5); }
'@ 0 @(
        'Y|3|3|bool'
    )

    Invoke-Case 'control-flow-errors' @'
int incomplete(int value) {
    if (value > 0) { return value; }
}
int badBreak() {
    break;
    return 0;
}
int main() { return 0; }
'@ 1 @(
        'D|BS0014|0|68|non-void function may complete without returning',
        'D|BS0012|92|98|break is only valid inside a loop'
    )

    Invoke-Case 'classes-metadata' @'
class Point {
    final int x;
    final int y;
    Point(this.x, this.y);
    int sum() { return this.x + this.y; }
}
int main() { return 0; }
'@ 0 @(
        'Y|8|8|Point',
        'S|3|4|0|123|Point|8|0',
        'S|4|5|25|31|Point.x|1|0',
        'S|5|5|43|49|Point.y|1|0',
        'S|6|8|55|77|Point.__init__|8|0',
        'S|7|6|83|120|Point.sum|1|0'
    )

    Invoke-Case 'classes' ([IO.File]::ReadAllText((Join-Path $root 'examples/classes.candle'))) 0 @(
        'Y|8|8|Point'
    )

    Invoke-Case 'collections' @'
int main() {
    List<int> values = [1, 2];
    values.add(3);
    int first = values[0];
    String text = "ok";
    int size = text.length;
    return first + size;
}
'@ 0 @(
        'Y|8|8|List<int>'
    )

    Invoke-Case 'mutations' @'
int main() {
    int value = 1;
    value++;
    ++value;
    value += 2;
    value -= 1;
    value *= 3;
    value /= 2;
    value %= 5;
    return value;
}
'@ 0 @(
        'Y|1|1|int'
    )

    Invoke-Case 'unsupported-expression' @'
int main() {
    alias value = null ?? 1;
    return value;
}
'@ 1 @(
        'D|BS0016|32|41|unsupported Bootstrap Semantic expression kind'
    )


    Invoke-Case 'exceptions-basic' ([IO.File]::ReadAllText((Join-Path $root 'examples/exceptions_basic.candle'))) 0 @(
        'S|4|2|57|102|error|0|0'
    )


    Invoke-Case 'generator-sync-linear' @'
Iterable<int> values() sync* {
    yield 1;
    yield 2;
}
int main() { return 0; }
'@ 0 @(
        'S|3|0|0|61|values|8|0',
        'Y|8|8|Iterable<int>'
    )

    Invoke-Case 'generator-yield-outside' @'
int main() {
    yield 1;
    return 0;
}
'@ 1 @()

    Invoke-Case 'generator-yield-type-error' @'
Iterable<int> values() sync* {
    yield "bad";
}
int main() { return 0; }
'@ 1 @()


    Invoke-Case 'continue-loop' @'
int main() {
    int total = 0;
    for (int i = 0; i < 5; i++) {
        if (i == 2) { continue; }
        total += i;
    }
    return total - 8;
}
'@ 0 @()

    Invoke-Case 'continue-outside-loop' @'
int main() {
    continue;
    return 0;
}
'@ 1 @()


    Invoke-Case 'continue-when' @'
int main() {
    int i = 0;
    int total = 0;
    when (i < 5) {
        i++;
        if (i == 2) { continue; }
        total += i;
    }
    return total - 13;
}
'@ 0 @()


    Invoke-Case 'continue-parallel-for' @'
int main() {
    int total = 0;
    parallel for (int i = 0; i < 5; i++) {
        if (i == 2) { continue; }
        total += i;
    }
    return total - 8;
}
'@ 0 @()

    Invoke-Case 'operator-index' @'
class IndexedBox {
    int value;
    IndexedBox(this.value);
    @operator int __get__(int index) { return this.value + index; }
    @operator void __set__(int index, int value) {}
}
int main() {
    IndexedBox box = IndexedBox(40);
    box[2] = 44;
    return box[0];
}
'@ 0 @(
        'Y|8|8|IndexedBox'
    )

    Invoke-Case 'operator-index-errors' @'
class BadBox {
    int value;
    BadBox(this.value);
    int __get__(int index) { return value; }
    @operator int __set__(String index, int value) { return value; }
}
int main() {
    BadBox box = BadBox(1);
    box[true] = "bad";
    return box[0];
}
'@ 1 @()

    Invoke-Case 'operator-index-inherited' @'
class BaseIndex {
    @operator int __get__(int index) { return index; }
    @operator void __set__(int index, int value) {}
}
class ChildIndex inherit BaseIndex {}
int main() {
    ChildIndex box = ChildIndex();
    box[1] = 2;
    return box[3];
}
'@ 0 @()

    Write-Host 'Bootstrap Semantic fail-closed acceptance passed (21/21, Rust+Native+Interpreter).'


}
finally {
    Pop-Location
}
