param(
    [string]$BaselineDll,
    [string]$Work = '.test-work'
)
$ErrorActionPreference = 'Stop'
New-Item $Work -ItemType Directory -Force | Out-Null
$root = (Resolve-Path "$PSScriptRoot/..").Path
if (!$BaselineDll) {
    $BaselineDll = "$Work/frozen-api-v1.dll"
    if (!(Test-Path -LiteralPath $BaselineDll)) {
        & zig cc -target x86-windows-gnu -O2 -shared "$PSScriptRoot/api_v1_fixture.c" -o $BaselineDll
        if ($LASTEXITCODE) { throw 'Could not build frozen v1 fixture' }
    }
}
$BaselineDll = (Resolve-Path -LiteralPath $BaselineDll).Path
& zig build-exe -O ReleaseSafe -target x86-windows-gnu --dep events "-Mroot=$PSScriptRoot/compat.zig" --dep game_adapter "-Mevents=$root/src/events.zig" "-Mgame_adapter=$root/adapter/proxy.zig" "-femit-bin=$Work/compat.exe"
if ($LASTEXITCODE) { throw 'Could not build current event dispatcher' }
& "$Work/compat.exe" $BaselineDll
if ($LASTEXITCODE) { throw 'v1 binary compatibility test failed' }
Get-FileHash -LiteralPath $BaselineDll
