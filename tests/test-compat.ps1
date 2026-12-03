param(
    [string]$BaselineDll,
    [string]$Work = '.test-work',
    [string]$CMake = 'cmake',
    [string]$VisualStudio
)
$ErrorActionPreference = 'Stop'
New-Item $Work -ItemType Directory -Force | Out-Null
$root = (Resolve-Path "$PSScriptRoot/..").Path
$cmakeArgs = @('-S', $root, '-B', "$Work/build", '-G', 'Visual Studio 17 2022', '-A', 'Win32', '-DLEGO_CORE_COMPAT=ON')
if ($VisualStudio) { $cmakeArgs += "-DCMAKE_GENERATOR_INSTANCE=$VisualStudio" }
& $CMake @cmakeArgs
if ($LASTEXITCODE) { throw 'Could not configure current event dispatcher' }
if (!$BaselineDll) {
    & $CMake --build "$Work/build" --config Release --target frozen-api-v1
    if ($LASTEXITCODE) { throw 'Could not build frozen v1 fixture' }
    $BaselineDll = "$Work/build/Release/frozen-api-v1.dll"
}
$BaselineDll = (Resolve-Path -LiteralPath $BaselineDll).Path
& $CMake --build "$Work/build" --config Release --target lego-core-compat
if ($LASTEXITCODE) { throw 'Could not build current event dispatcher' }
& "$Work/build/Release/lego-core-compat.exe" $BaselineDll
if ($LASTEXITCODE) { throw "v1 binary compatibility test failed ($LASTEXITCODE)" }
Get-FileHash -LiteralPath $BaselineDll
