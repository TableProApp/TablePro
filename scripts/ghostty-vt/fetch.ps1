# Windows twin of fetch.sh: the libghostty-vt tarballs and this host's Zig, each checked against ghostty-vt.lock.
# usage: fetch.ps1 [folder]    default: .cache\ghostty-vt at the top of the repository
# A file whose sha256 already matches is kept. stdout gets the KEY=value lines "$env:GITHUB_ENV" takes.
param([string]$Folder = '')

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$lock = Join-Path $root 'core\crates\ghostty-vt-sys\ghostty-vt.lock'
if (-not $Folder) { $Folder = Join-Path $root '.cache\ghostty-vt' }
New-Item -ItemType Directory -Force $Folder | Out-Null
$Folder = (Resolve-Path $Folder).Path

$arch = switch ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture) {
    'X64' { 'x86_64' }
    'Arm64' { 'aarch64' }
    default { throw "no Zig in the lock for $_" }
}

$records = @{}
foreach ($line in Get-Content $lock) {
    if ($line -match '^\s*(#|$)') { continue }
    $name, $file, $sha256, $url = $line.Trim() -split '\s+'
    $records[$name] = @{ File = $file; Sha256 = $sha256.ToLowerInvariant(); Url = $url }
}

function Get-Sha256([string]$Path) {
    (Get-FileHash -Algorithm SHA256 $Path).Hash.ToLowerInvariant()
}

function Get-Locked([string]$Name) {
    $record = $records[$Name]
    if (-not $record) { throw "$lock has no $Name record" }
    $target = Join-Path $Folder $record.File
    if ((Test-Path $target) -and ((Get-Sha256 $target) -eq $record.Sha256)) {
        [Console]::Error.WriteLine("kept $($record.File)")
        return $record
    }
    [Console]::Error.WriteLine("downloading $($record.Url)")
    Invoke-WebRequest -Uri $record.Url -OutFile "$target.part" -UseBasicParsing
    $actual = Get-Sha256 "$target.part"
    if ($actual -ne $record.Sha256) {
        Remove-Item -Force "$target.part"
        throw "$($record.File) has sha256 $actual, the lock pins $($record.Sha256)"
    }
    Move-Item -Force "$target.part" $target
    [Console]::Error.WriteLine("checked $($record.File)")
    $record
}

Get-Locked 'ghostty-vt-source' | Out-Null
Get-Locked 'ghostty-vt-deps' | Out-Null
$zipRecord = Get-Locked "zig-$arch-windows"

$stem = [IO.Path]::GetFileNameWithoutExtension($zipRecord.File)
$want = $stem.Split('-')[-1]
$zigDir = Join-Path $Folder $stem
$zig = Join-Path $zigDir 'zig.exe'
$have = if (Test-Path $zig) { (& $zig version) } else { '' }
if ($have -ne $want) {
    [Console]::Error.WriteLine("unpacking $($zipRecord.File)")
    foreach ($dir in @($zigDir, "$zigDir.part")) {
        if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $Folder $zipRecord.File), "$zigDir.part")
    Move-Item (Join-Path "$zigDir.part" $stem) $zigDir
    Remove-Item -Recurse -Force "$zigDir.part"
}
if ((& $zig version) -ne $want) { throw "$zig is not Zig $want" }

"GHOSTTY_VT_SOURCES=$Folder"
"ZIG=$zig"
