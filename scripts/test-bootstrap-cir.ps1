param([switch]$KeepOutput)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    python scripts/sync-bootstrap-cir.py
    if ($LASTEXITCODE -ne 0) { throw 'Bootstrap CIR generated entry is stale' }
    cargo build -q -p candle-cli --bin candlec
    if ($LASTEXITCODE -ne 0) { throw 'failed to build Stage 0 candlec' }
    $compiler = Join-Path $root 'target/debug/candlec.exe'
    $buildDir = Join-Path $root 'build/bootstrap'
    $cir = Join-Path $buildDir 'candle-cir.exe'
    $inputPath = Join-Path $buildDir 'input.candle'
    & $compiler build 'build/bootstrap/generated/cir.candle' --release -o $cir
    if ($LASTEXITCODE -ne 0) { throw 'Stage 0 failed to compile Bootstrap CIR' }

    function Assert-CirProtocol([string]$name,[string[]]$lines) {
        $functions = @($lines | Where-Object { $_ -match '^F\|' })
        for($f=0;$f -lt $functions.Count;$f++){
            if($functions[$f] -notmatch "^F\|$f\|"){ throw "${name}: CIR function IDs are not contiguous" }
            $locals = @($lines | Where-Object { $_ -match "^[PL]\|$f\|" })
            $localIds = @($locals | ForEach-Object { if($_ -match "^[PL]\|$f\|(\d+)\|"){ [int]$Matches[1] } })
            for($l=0;$l -lt $localIds.Count;$l++){ if($localIds[$l] -ne $l){ throw "${name}: CIR local IDs are not contiguous in function $f" } }

            $blocks=@($lines | Where-Object { $_ -match "^K\|$f\|" })
            for($b=0;$b -lt $blocks.Count;$b++){
                if($blocks[$b] -ne "K|$f|$b"){ throw "${name}: CIR block IDs are not contiguous in function $f" }
                $terms=@($lines | Where-Object { $_ -match "^R\|$f\|$b\|" })
                if($terms.Count -ne 1){ throw "${name}: CIR block $f/$b does not have exactly one terminator" }
            }

            $defined = New-Object 'System.Collections.Generic.HashSet[int]'
            $instructions = @($lines | Where-Object { $_ -match "^I\|$f\|" })
            $expectedValue = 0
            foreach($line in $instructions){
                $parts=$line -split '\|',8
                $block=[int]$parts[2]; $index=[int]$parts[3]; $kind=[int]$parts[4]; $result=[int]$parts[5]
                $ops = if($parts[7] -eq ''){@()}else{@($parts[7] -split ',' | ForEach-Object {[int]$_})}
                $blockInstructions=@($instructions | Where-Object { $_ -match "^I\|$f\|$block\|" })
                if($index -lt 0 -or $index -ge $blockInstructions.Count){ throw "${name}: invalid CIR instruction index $index in block $f/$block" }
                if($result -lt -1){ throw "${name}: invalid negative CIR result $result" }
                if($result -ge 0){
                    if($result -ne $expectedValue){ throw "${name}: CIR value IDs are not contiguous in function $f" }
                    [void]$defined.Add($result); $expectedValue++
                }
                $expectedArity = switch($kind){ 0 {0};1 {0};2 {0};3 {0};4 {0};5 {0};6 {1};7 {2};8 {1};9 {2};12 {1};13 {2};16 {2};18 {1};19 {1};default {-1} }
                if($expectedArity -ge 0 -and $ops.Count -ne $expectedArity){ throw "${name}: CIR opcode $kind has invalid operand count" }
                if($kind -eq 14 -and $ops.Count -lt 1){ throw "${name}: CIR MethodCall requires a receiver operand" }
                for($o=0;$o -lt $ops.Count;$o++){
                    $isLocal = $kind -eq 6 -or ($kind -eq 7 -and $o -eq 0)
                    if($ops[$o] -lt 0){ throw "${name}: negative CIR operand escaped into protocol" }
                    if($isLocal){ if($ops[$o] -ge $localIds.Count){ throw "${name}: CIR local operand $($ops[$o]) is out of range" } }
                    elseif(-not $defined.Contains($ops[$o])){ throw "${name}: CIR value operand $($ops[$o]) is undefined" }
                }
            }
            foreach($line in $lines | Where-Object { $_ -match "^R\|$f\|" }){
                $parts=$line -split '\|',5; $kind=[int]$parts[3]
                $ops=if($parts[4] -eq ''){@()}else{@($parts[4] -split ','|ForEach-Object{[int]$_})}
                $validArity=($kind -eq 0 -and $ops.Count -eq 1) -or ($kind -eq 1 -and $ops.Count -eq 3) -or ($kind -eq 2 -and $ops.Count -le 1) -or ($kind -eq 3 -and $ops.Count -eq 0) -or ($kind -eq 4 -and $ops.Count -eq 0) -or ($kind -eq 5 -and $ops.Count -eq 2) -or ($kind -eq 6 -and $ops.Count -eq 0)
                if(-not $validArity){ throw "${name}: CIR terminator $kind has invalid operand count" }
                if($kind -eq 0 -and ($ops[0] -lt 0 -or $ops[0] -ge $blocks.Count)){ throw "${name}: CIR jump target is invalid" }
                if($kind -eq 1){
                    if(-not $defined.Contains($ops[0])){ throw "${name}: CIR branch condition is undefined" }
                    if($ops[1] -lt 0 -or $ops[1] -ge $blocks.Count -or $ops[2] -lt 0 -or $ops[2] -ge $blocks.Count){ throw "${name}: CIR branch target is invalid" }
                }
                if($kind -eq 2 -and $ops.Count -eq 1 -and -not $defined.Contains($ops[0])){ throw "${name}: CIR return value is undefined" }
                if($kind -eq 5){
                    if(-not $defined.Contains($ops[0])){ throw "${name}: CIR generator yield value is undefined" }
                    if($ops[1] -lt 0 -or $ops[1] -ge $blocks.Count){ throw "${name}: CIR generator resume target is invalid" }
                }
            }
        }
    }

    function Invoke-Case([string]$name,[string]$source,[int]$expectedExit,[string[]]$required) {
        [IO.File]::WriteAllText($inputPath,$source,[Text.UTF8Encoding]::new($false))
        $nativePath=Join-Path $buildDir "cir-$name.native.txt"; $interpreterPath=Join-Path $buildDir "cir-$name.interpreter.txt"; $rustPath=Join-Path $buildDir "cir-$name.rust.txt"
        $previousErrorAction=$ErrorActionPreference; $ErrorActionPreference='Continue'
        & $cir *> $nativePath; $nativeExit=$LASTEXITCODE
        & $compiler run 'build/bootstrap/generated/cir.candle' --backend interpreter *> $interpreterPath; $interpreterExit=$LASTEXITCODE
        $ErrorActionPreference=$previousErrorAction
        if($nativeExit -ne $expectedExit){ throw "$name Native exited $nativeExit; expected $expectedExit" }
        if($interpreterExit -ne $expectedExit){ throw "$name Interpreter exited $interpreterExit; expected $expectedExit" }
        $nativeRaw=@(Get-Content -Encoding utf8 $nativePath); $interpreterRaw=@(Get-Content -Encoding utf8 $interpreterPath)
        if(Compare-Object $nativeRaw $interpreterRaw -SyncWindow 0){ throw "$name Native/Interpreter differ" }
        # Bootstrap CIR emits one record per line, matching the stable dump
        # protocol directly, so no line folding is needed.
        $lines=$nativeRaw
        $previousErrorAction=$ErrorActionPreference; $ErrorActionPreference='Continue'
        & $compiler emit cir-stable-dump $inputPath *> $rustPath; $rustExit=$LASTEXITCODE
        $ErrorActionPreference=$previousErrorAction
        if($rustExit -ne $expectedExit){ throw "$name Rust adapter exited $rustExit; expected $expectedExit" }
        $rust=@(Get-Content -Encoding utf8 $rustPath)
        if(Compare-Object $lines $rust -SyncWindow 0){ throw "$name Rust/Candle CIR dumps differ" }

        Assert-CirProtocol $name $lines
        foreach($pattern in $required){ if(-not($lines|Where-Object{$_ -eq $pattern})){ throw "$name missing: $pattern" } }
        if(-not $KeepOutput){Remove-Item $nativePath,$interpreterPath,$rustPath -Force}
        Write-Host "PASS $name (Rust=Native=Interpreter)"
    }

    Invoke-Case 'linear' @'
int add(int a, int b) { return a + b; }
int main() {
    alias result = add(20, 22);
    print(result);
    return 0;
}
'@ 0 @(
        'F|0|add|int','P|0|0|a|int','P|0|1|b|int','F|1|main|int','L|1|0|result|int|1'
    )
    Invoke-Case 'factorial' ([IO.File]::ReadAllText((Join-Path $root 'examples/factorial.candle'))) 0 @(
        'F|0|factorial|int','K|0|0','K|0|1','K|0|2','K|0|3'
    )

    Invoke-Case 'loop' @'
int sum(int limit) {
    int result = 0;
    for (int index = 0; index < limit; index++) {
        if (index == 3) { break; }
        result = result + index;
    }
    return result;
}
int main() { return sum(10); }
'@ 0 @(
        'F|0|sum|int','K|0|1','K|0|2','K|0|3','K|0|4'
    )

    Invoke-Case 'classes' ([IO.File]::ReadAllText((Join-Path $root 'examples/classes.candle'))) 0 @(
        'F|0|Point.__init__|void',
        'P|0|0|$this|object:Point',
        'F|1|Point.sum|int',
        'F|2|main|int'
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
        'F|0|main|int',
        'L|0|0|values|List<int>|1'
    )

    Invoke-Case 'mutations' @'
int main() {
    int value = 1;
    int post = value++;
    int pre = ++value;
    value += 2;
    value -= 1;
    value *= 3;
    value /= 2;
    value %= 5;
    return value - 1;
}
'@ 0 @(
        'F|0|main|int',
        'L|0|1|post|int|1',
        'L|0|2|pre|int|1',
        'I|0|0|6|7|-1||1,1',
        'I|0|0|11|7|-1||2,6',
        'I|0|0|14|9|9|+|8,7',
        'I|0|0|18|9|12|-|11,10',
        'I|0|0|22|9|15|*|14,13',
        'I|0|0|26|9|18|/|17,16',
        'I|0|0|30|9|21|%|20,19'
    )

    Invoke-Case 'unsupported-expression' @'
int main() {
    alias value = null ?? 1;
    return value;
}
'@ 1 @(
        'D|BC0001|32|41|unsupported Bootstrap CIR expression kind'
    )


    Invoke-Case 'unsupported-mutation-target' @'
int main() {
    int value = 1;
    (value + 1)++;
    return value;
}
'@ 1 @()

    Invoke-Case 'unknown-call-target' @'
int main() {
    alias value = missing(1);
    return 0;
}
'@ 1 @()


    Invoke-Case 'exceptions-basic' ([IO.File]::ReadAllText((Join-Path $root 'examples/exceptions_basic.candle'))) 0 @(
        'L|0|0|__exception|<exception>|1',
        'L|0|1|error|<exception>|0',
        'R|0|0|0|1',
        'R|0|1|0|2',
        'R|0|2|0|3'
    )

    Invoke-Case 'exceptions-uncaught' @'
int main() {
    throw "failure";
}
'@ 0 @(
        'I|0|0|1|19|-1||0',
        'R|0|0|4|'
    )

    Invoke-Case 'exceptions-typed-catch-unsupported' @'
class DemoError {
    String message;
    DemoError(this.message);
}
int main() {
    try { throw DemoError("failure"); }
    catch (DemoError error) { print(error.message); }
    return 0;
}
'@ 1 @()


    Invoke-Case 'exceptions-cross-function-unsupported' ([IO.File]::ReadAllText((Join-Path $root 'examples/exceptions_cross_function.candle'))) 1 @()

    Invoke-Case 'exceptions-final-return-unsupported' ([IO.File]::ReadAllText((Join-Path $root 'examples/exceptions_final_return.candle'))) 1 @()


    Invoke-Case 'generator-sync-linear' @'
Iterable<int> values() sync* {
    yield 1;
    yield 2;
}
int main() { return 0; }
'@ 0 @(
        'F|0|values|Iterable<int>',
        'R|0|0|5|0,1',
        'R|0|1|5|1,2',
        'R|0|2|6|'
    )

    Invoke-Case 'generator-async-unsupported' @'
Stream<int> values() async* { yield 1; }
int main() { return 0; }
'@ 1 @()

    Invoke-Case 'generator-control-flow-unsupported' @'
Iterable<int> values() sync* {
    if (true) { yield 1; }
}
int main() { return 0; }
'@ 1 @()

    Invoke-Case 'generator-yield-call-unsupported' @'
int one() { return 1; }
Iterable<int> values() sync* { yield one(); }
int main() { return 0; }
'@ 1 @()


    Invoke-Case 'generator-call-unsupported' @'
Iterable<int> values() sync* { yield 1; }
int main() {
    alias stream = values();
    return 0;
}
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
        'F|1|IndexedBox.__get__|int',
        'F|2|IndexedBox.__set__|void',
        'F|3|main|int'
    )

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
'@ 0 @(
        'F|0|BaseIndex.__get__|int',
        'F|1|BaseIndex.__set__|void',
        'F|2|main|int'
    )

    Invoke-Case 'operator-index-builtins' @'
char stringAt(String text, int index) { return text[index]; }
int listAt(List<int> values, int index) {
    values[index] = 7;
    return values[index];
}
int mapAt(Map<String, int> values, String key) {
    values[key] = 9;
    return values[key];
}
int main() { return 0; }
'@ 0 @(
        'F|0|stringAt|char',
        'F|1|listAt|int',
        'F|2|mapAt|int',
        'F|3|main|int'
    )

    Write-Host 'Bootstrap CIR fail-closed acceptance passed (26/26, Rust+Native+Interpreter).'



} finally { Pop-Location }
