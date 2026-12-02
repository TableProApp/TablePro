[CmdletBinding()]
param(
    [ValidateSet('x64', 'arm64')]
    [string]$Architecture = 'x64',

    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'

$repositoryRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$bridgeDirectory = Join-Path $repositoryRoot 'apple\Native\HanaBridge'
$moduleFile = Join-Path $bridgeDirectory 'go.mod'
$helperName = 'tablepro-hana-helper.exe'

if (-not $OutputDirectory) {
    $OutputDirectory = Join-Path $repositoryRoot "windows\_build\hana\win-$Architecture"
}
$OutputDirectory = [System.IO.Path]::GetFullPath($OutputDirectory)
$output = Join-Path $OutputDirectory $helperName

if (-not (Get-Command go -ErrorAction SilentlyContinue)) {
    throw 'Go is required to build tablepro-hana-helper. Install it from https://go.dev/dl/.'
}

$toolchainLine = Get-Content -LiteralPath $moduleFile |
    Where-Object { $_ -match '^toolchain\s+(\S+)\s*$' } |
    Select-Object -First 1
if (-not $toolchainLine -or $toolchainLine -notmatch '^toolchain\s+(\S+)\s*$') {
    throw "$moduleFile has no toolchain line."
}
$goToolchain = $Matches[1]
$goArchitecture = if ($Architecture -eq 'arm64') { 'arm64' } else { 'amd64' }

New-Item -ItemType Directory -Force -Path $OutputDirectory | Out-Null

$savedEnvironment = @{}
foreach ($name in 'GOTOOLCHAIN', 'GOWORK', 'GOFLAGS', 'CGO_ENABLED', 'GOOS', 'GOARCH') {
    $savedEnvironment[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}

try {
    $env:GOTOOLCHAIN = $goToolchain
    $env:GOWORK = 'off'
    $env:GOFLAGS = ''
    $env:CGO_ENABLED = '0'
    $env:GOOS = 'windows'
    $env:GOARCH = $goArchitecture

    Push-Location $bridgeDirectory
    try {
        & go build -trimpath -buildvcs=false '-ldflags=-s -w' -o $output .
        if ($LASTEXITCODE -ne 0) {
            throw "go build failed with exit code $LASTEXITCODE."
        }
    }
    finally {
        Pop-Location
    }
}
finally {
    foreach ($entry in $savedEnvironment.GetEnumerator()) {
        [Environment]::SetEnvironmentVariable($entry.Key, $entry.Value, 'Process')
    }
}

Write-Output $output
