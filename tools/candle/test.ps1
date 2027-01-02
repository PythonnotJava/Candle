# Run the built project launcher against isolated package trees and a local Git checkout.
param([string]$Launcher = "$PSScriptRoot\..\..\bin\candle.exe")
$ErrorActionPreference = 'Stop'
$Launcher = (Resolve-Path -LiteralPath $Launcher).Path
$Sdk = (Resolve-Path -LiteralPath "$PSScriptRoot\..\..").Path
$Scratch = Join-Path $Sdk ("build\candle-tests\" + [guid]::NewGuid().ToString('N'))
$OldRoot = $env:CANDLE_ROOT
$OldLib = $env:CANDLE_LIB
$script:Tests = 0

function Write-Fixture([string]$Path, [string]$Text) {
    $file = Join-Path $Scratch $Path
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($file))
    [IO.File]::WriteAllText($file, $Text, [Text.UTF8Encoding]::new($false))
}

function Write-Manifest([string]$Directory, [string]$Package, [string]$Fields = '', [string]$Version = '>=0.1.1') {
    Write-Fixture "$Directory/SKILL.md" @"
---
name: demo
description: "Local fixture"
metadata:
  format: "1"
  package: "$Package"
  sdk: "$Version"
$Fields
---
# Documentation
"@
}

function Assert-Launcher([string[]]$Arguments, [string]$Expected, [switch]$Reject) {
    $lines = & $Launcher @Arguments 2>&1
    $exitCode = $LASTEXITCODE
    $output = $lines -join [Environment]::NewLine
    if (($Reject.IsPresent -ne ($exitCode -ne 0)) -or $output -notmatch $Expected -or
        ($Reject -and $output -match 'PROGRAM_STARTED')) {
        throw "candle $Arguments exited $exitCode (expected '$Expected')`n$output"
    }
    $script:Tests++
    Write-Host "PASS $script:Tests  $Arguments  [$Expected]"
}

function Invoke-FixtureGit([string[]]$Arguments) {
    & git -C "$Scratch/packages/mathbox" @Arguments
    if ($LASTEXITCODE -ne 0) { throw "fixture git $Arguments failed" }
}

try {
    $env:CANDLE_ROOT = $Sdk
    $env:CANDLE_LIB = "$Scratch/packages"
    Write-Fixture 'packages/mathbox/lib/mathbox.candle' 'int testNumber() => 42;'
    Write-Fixture 'plain project/mathbox.candle' 'int testNumber() => 7;'
    Write-Fixture 'plain project/main.candle' @'
import yaml.yaml;
import mathbox;
// import missing_dependency;
int main() { print("import not_a_package;"); print(testNumber()); return 0; }
'@
    Write-Fixture 'demo/src/main.candle' @'
import helper;
int main() { print("PROGRAM_STARTED"); print(resultNumber()); return 0; }
'@
    Write-Fixture 'demo/src/helper.candle' 'import mathbox; int resultNumber() => testNumber();'
    Push-Location $Scratch
    try {
        $sdkVersion = (& "$Sdk/bin/candlec.exe" --version).Split(' ')[1]
        Assert-Launcher @('--version') ('^candle ' + [regex]::Escape($sdkVersion) + '$')
        Write-Fixture 'packages/packaged/lib/packaged.candle' 'int libraryValue() => 12;'
        Write-Manifest packages/packaged packaged '  version: "0.1.0"' '>=0.1.2'
        Write-Fixture 'installed/main.candle' 'import packaged; int main() { print(libraryValue()); return 0; }'
        Assert-Launcher @('init','installed') 'Created .*SKILL.md'
        $auto = Get-Content -LiteralPath installed/SKILL.md -Raw -Encoding utf8
        if (!$auto.Contains('packaged: 0.1.0') -or !$auto.Contains("^$sdkVersion")) { throw 'Package and SDK versions confused' }
        Assert-Launcher @('run','installed/main.candle','--backend','interpreter') '12'
        Write-Manifest installed installed '  dependencies: {packaged: ">=0.1.1"}'
        Assert-Launcher @('check','installed/main.candle') 'installed package version is 0.1.0' -Reject
        Write-Manifest installed installed '  dependencies: {packaged: "git:https://example.invalid/packaged.git#v0.1.0"}'
        Assert-Launcher @('deps','installed/main.candle') 'cannot verify' -Reject
        Write-Manifest installed installed '  dependencies: {packaged: "^0.1.0"}'
        Assert-Launcher @('deps','installed/main.candle') 'packaged \(0.1.0\)'
        Write-Fixture 'client/main.candle' 'import alpha; int main() { print(alphaValue()); return 0; }'
        Write-Fixture 'vendor/alpha/lib/alpha.candle' 'import zeta; int alphaValue() => zetaValue();'
        Write-Fixture 'other/zeta/lib/zeta.candle' 'int zetaValue() => 43;'
        Write-Manifest client client '  dependencies: {alpha: "../vendor/alpha", zeta: "../other/zeta"}'
        Write-Manifest vendor/alpha alpha '  dependencies: {zeta: "^0.1.1"}'
        Write-Manifest other/zeta zeta '  version: "0.1.1"'
        Assert-Launcher @('run','client/main.candle','--backend','interpreter') '43'
        Write-Manifest other/zeta zeta '  version: "0.1.0"'
        Assert-Launcher @('deps','client/main.candle') 'installed package version is 0.1.0' -Reject
        Write-Manifest client client '  dependencies: {alpha: "../vendor/alpha"}'
        Write-Fixture 'vendor/zeta/lib/zeta.candle' 'int zetaValue() => 44;'
        Write-Manifest vendor/zeta zeta '  version: "0.1.1"'
        Assert-Launcher @('run','client/main.candle','--backend','interpreter') '44'
        $run = @('run', 'demo/src/main.candle', '--backend', 'interpreter')
        Assert-Launcher @('deps', 'plain project/main.candle') 'No third-party'
        Assert-Launcher @('run', 'plain project/main.candle', '--backend', 'interpreter') '7'
        if (Test-Path -LiteralPath 'plain project/SKILL.md') { throw 'Unexpected generated manifest' }
        Write-Fixture 'plain project/build/generated.candle' 'import missing_build_input;'
        Write-Fixture 'plain project/.env' 'ignored'
        Write-Fixture 'plain project/subapp/SKILL.md' 'independent project'
        Write-Fixture 'plain project/subapp/main.candle' 'import missing_nested_input;'
        Assert-Launcher @('init','plain project','--dry-run') 'candle:tree:start'
        if (Test-Path -LiteralPath 'plain project/SKILL.md') { throw 'Preview wrote a manifest' }
        Push-Location 'plain project'
        try {
            Assert-Launcher @('init','--description','Example: "local only"') 'Created .*SKILL.md'
            $actual = (Get-ChildItem -File -Filter SKILL.md).Name
            if ($actual -cne 'SKILL.md') { throw "Unexpected manifest name $actual" }
            $plain = Get-Content -LiteralPath SKILL.md -Raw -Encoding utf8
            if ($plain -notmatch 'name: plain-project' -or $plain -notmatch 'package: plain_project' -or
                $plain -notmatch 'main.candle' -or $plain -match 'dependencies:|generated.candle|\.env|version:|private:|kind:') {
                throw "Unexpected generated manifest $plain"
            }
            $before = (Get-FileHash -LiteralPath SKILL.md).Hash
            Assert-Launcher @('init') 'already exists' -Reject
            if ($before -ne (Get-FileHash -LiteralPath SKILL.md).Hash) { throw 'Existing manifest changed' }
            Assert-Launcher @('check') 'checked'
        } finally { Pop-Location }
        Write-Fixture 'untouched/skill.md' 'my own notes'
        Assert-Launcher @('init', 'untouched') 'already exists' -Reject
        if ((Get-Content -LiteralPath 'untouched/skill.md' -Raw) -ne 'my own notes') { throw 'Notes changed' }
        Write-Fixture 'new_app/src/helper.candle' 'import mathbox; int helperNumber() => testNumber();'
        Write-Fixture 'new_app/src/main.candle' 'import helper; int main() { print(helperNumber()); return 0; }'
        Assert-Launcher @('init','new_app','--name','new-app','--sdk','>=0.1.1') 'Created .*SKILL.md'
        $generated = Get-Content -LiteralPath new_app/SKILL.md -Raw -Encoding utf8
        if ($generated -notmatch 'mathbox: ../packages/mathbox' -or $generated -match 'helper:') {
            throw "Expected one relative dependency in $generated"
        }
        Assert-Launcher @('run','new_app/src/main.candle','--backend','interpreter') '42'
        Assert-Launcher @('run', "$Sdk/grammar_template/pkgs/main.candle", '--backend', 'interpreter',
            '--', "$Scratch/new_app/SKILL.md") 'dependencies\[mathbox\]'
        Write-Fixture 'browser/main.candle' 'import util; int main() { return 0; }'
        Write-Fixture 'browser/util.candle' 'int localOnly() => 1;'
        Write-Fixture 'browser/util.web.candle' 'import mathbox; int localOnly() => testNumber();'
        Assert-Launcher @('deps', 'browser/main.candle') 'No third-party'
        Assert-Launcher @('deps', 'browser/main.candle', '--target','web') 'missing SKILL.md.*mathbox' -Reject
        Write-Fixture 'unknown/main.candle' 'import does_not_exist; int main() { return 0; }'
        Assert-Launcher @('check','unknown/main.candle') 'cannot resolve import' -Reject
        Assert-Launcher @('init','unknown') 'cannot resolve import' -Reject
        if (Test-Path -LiteralPath 'unknown/SKILL.md') { throw 'Partial manifest left behind' }
        Assert-Launcher @('init','unknown','--no-deps') 'Created .*SKILL.md'
        Write-Fixture 'exitcode/main.candle' 'int main() { return 37; }'
        & $Launcher run 'exitcode/main.candle' --backend interpreter
        if ($LASTEXITCODE -ne 37) { throw 'Child exit code lost' }
        Assert-Launcher $run 'missing SKILL.md.*mathbox' -Reject
        Write-Manifest demo demo
        Assert-Launcher $run "undeclared dependency 'mathbox'" -Reject
        Write-Manifest demo demo '  dependencies: {missing: "^any"}'
        Assert-Launcher $run 'not installed' -Reject
        Write-Manifest demo demo '' '>=999.0.0'
        Assert-Launcher $run 'requires SDK' -Reject
        Write-Manifest demo demo '  target: [web]'
        Assert-Launcher $run 'target.*windows' -Reject
        Write-Manifest demo demo '  native: {windows-x64: "bin/demo.lib"}'
        Assert-Launcher $run 'native.windows-x64' -Reject
        Write-Manifest demo demo '  dependencies: {mathbox: "../packages/mathbox"}'
        Assert-Launcher $run '42'
        Write-Manifest demo demo '  dependencies: {mathbox: "^1.2.0"}'
        Assert-Launcher $run 'cannot verify' -Reject

        Invoke-FixtureGit @('init', '--quiet')
        Invoke-FixtureGit @('add', 'lib/mathbox.candle')
        Invoke-FixtureGit @('-c','user.name=Candle Test','-c','user.email=test@example.invalid',
            'commit','--quiet','--no-gpg-sign','-m','fixture')
        Invoke-FixtureGit @('tag', 'v1.2.3')
        Invoke-FixtureGit @('remote', 'add', 'origin', 'https://example.invalid/mathbox.git')
        Write-Fixture 'tagged/main.candle' 'import mathbox; int main() { print(testNumber()); return 0; }'
        Assert-Launcher @('init','tagged') 'Created .*SKILL.md'
        if ((Get-Content -LiteralPath tagged/SKILL.md -Raw) -notmatch 'mathbox: 1.2.3') { throw 'Expected exact release tag' }
        Assert-Launcher @('run','tagged/main.candle','--backend','interpreter') '42'
        Assert-Launcher $run '42'
        Write-Manifest demo demo '  dependencies: {mathbox: ">=1.2.4 <2.0.0"}'
        Assert-Launcher $run 'requires >=1.2.4' -Reject
        Write-Manifest demo demo '  dependencies: {mathbox: ^any}'
        Assert-Launcher $run '42'
        Write-Manifest demo demo '  dependencies: {mathbox: "git:https://example.invalid/mathbox.git#v1.2.3"}'
        Assert-Launcher $run '42'
        Write-Manifest demo demo '  dependencies: {mathbox: "git:https://example.invalid/other.git#v1.2.3"}'
        Assert-Launcher $run 'origin differs' -Reject
        Write-Fixture 'outside/bridge/lib/bridge.candle' 'import mathbox; int bridgeNumber() => testNumber();'
        Write-Fixture 'demo/src/helper.candle' 'import bridge; int resultNumber() => bridgeNumber();'
        Write-Manifest demo demo '  dependencies: {bridge: "../outside/bridge"}'
        Assert-Launcher $run 'missing SKILL.md.*mathbox' -Reject
        Write-Manifest outside/bridge bridge '  dependencies: {mathbox: "1.2.3"}'
        Assert-Launcher $run '42'
        Write-Fixture 'outside/mathbox/lib/mathbox.candle' 'int testNumber() => 99;'
        Assert-Launcher $run 'resolves to.*expected' -Reject
        Write-Manifest outside/bridge bridge '  dependencies: {mathbox: "../mathbox"}'
        Assert-Launcher $run '99'
        Write-Manifest demo demo '  dependencies: {bridge: "../outside/bridge", mathbox: ^any}'
        Write-Fixture 'demo/src/main.candle' @'
import helper;
import mathbox;
int main() { print("PROGRAM_STARTED"); print(testNumber()); return 0; }
'@
        Assert-Launcher $run 'resolves to.*expected' -Reject

        Write-Fixture 'packages/mathbox/lib/extra.candle' 'int extraNumber() => 3;'
        Write-Fixture 'split/main.candle' 'import mathbox; import mathbox.extra; int main() { print("PROGRAM_STARTED"); return 0; }'
        Write-Manifest split split '  dependencies: {mathbox: "../outside/mathbox"}'
        Assert-Launcher @('run','split/main.candle','--backend','interpreter') 'resolves to.*expected' -Reject
        Write-Manifest tools tools '  mcp: {entry: "handler.candle", transport: stdio}'
        Copy-Item -LiteralPath "$Sdk/grammar_template/symbol/mcp_tools.candle" -Destination 'tools/handler.candle'
        Push-Location 'tools'
        try { Assert-Launcher @('check','--mcp') 'checked .*successfully' }
        finally { Pop-Location }

        Assert-Launcher @('run', "$Sdk/grammar_template/pkgs/main.candle", '--backend', 'interpreter',
            '--', "$Sdk/grammar_template/pkgs/SKILL.md") 'dependencies\[skill_parser\]'
        $env:CANDLE_LIB = $null
        Write-Fixture 'fallback/main.candle' 'import skill_parser; int main() { return 0; }'
        Assert-Launcher @('deps','fallback/main.candle') 'missing SKILL.md.*skill_parser' -Reject
        $env:CANDLE_LIB = "$Scratch/packages"
        Assert-Launcher @('deps','fallback/main.candle') 'cannot resolve import' -Reject
        Assert-Launcher @('build','plain project/main.candle','--release','-o',"$Scratch/smoke.exe") 'built'
        if ((& "$Scratch/smoke.exe" | Select-Object -Last 1) -ne '7') { throw 'Wrong native result' }
        Write-Host "Passed $script:Tests launcher checks and native execution."
    } finally { Pop-Location }
} finally {
    $env:CANDLE_ROOT = $OldRoot
    $env:CANDLE_LIB = $OldLib
}
