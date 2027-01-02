# Builds Kinwell Design and writes the installer and a portable zip to dist/.
# Needs Rust and NSIS 3 (makensis).
param(
    [string]$Target = 'x86_64-pc-windows-msvc',
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
Set-Location $root

$metadata = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
$version = ($metadata.packages | Where-Object name -EQ 'tandem-app').version
$numeric = ($version -replace '[-+].*$', '') + '.0'

if (-not $SkipBuild) {
    cargo build --release --locked --target $Target -p tandem-app
}
$binary = Join-Path $metadata.target_directory "$Target/release/kinwell-design.exe"
if (-not (Test-Path $binary)) { throw "Missing $binary" }

$makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
if (-not $makensis) {
    $makensis = @(${env:ProgramFiles(x86)}, $env:ProgramFiles) |
        Where-Object { $_ } |
        ForEach-Object { Join-Path $_ 'NSIS/makensis.exe' } |
        Where-Object { Test-Path $_ } |
        Select-Object -First 1
}
if (-not $makensis) { throw 'makensis not found. Install NSIS 3.' }

$dist = Join-Path $root 'dist'
New-Item -ItemType Directory -Force $dist | Out-Null
$signScript = Join-Path $PSScriptRoot 'sign.ps1'
$icons = Join-Path $root 'crates/tandem-icons/app-icon'
$name = "KinwellDesign-$version-windows-x64"

& $signScript $binary

# The "licenses" folder, and the lines that let the uninstaller remove just it.
$licenses = Join-Path $dist 'licenses'
$removeLicenses = Join-Path $dist 'remove-licenses.nsh'
if (Test-Path $licenses) { Remove-Item -Recurse -Force $licenses }
New-Item -ItemType Directory $licenses | Out-Null
$deletes = foreach ($line in Get-Content (Join-Path $root 'packaging/licenses.txt')) {
    if ($line -match '^\s*(#|$)') { continue }
    $as, $from = -split $line
    Copy-Item (Join-Path $root $from) (Join-Path $licenses $as)
    'Delete "$INSTDIR\licenses\{0}"' -f $as
}
$notices = 'Third-party-licenses.txt'
python (Join-Path $root 'packaging/third-party.py') --target $Target --out (Join-Path $licenses $notices)
$deletes += 'Delete "$INSTDIR\licenses\{0}"' -f $notices
Set-Content $removeLicenses $deletes

# NSIS takes /D defines on every system; /V2 shows warnings and errors only.
$defines = @(
    "-DVERSION=$version",
    "-DVERSION_NUMERIC=$numeric",
    "-DBINARY=$binary",
    "-DLICENSES=$licenses",
    "-DREMOVE_LICENSES=$removeLicenses",
    "-DOUTFILE=$(Join-Path $dist "$name-setup.exe")",
    "-DAPP_ICON=$(Join-Path $icons 'kinwell.ico')",
    "-DDOC_ICON=$(Join-Path $icons 'kinwell-document.ico')"
)
if ($env:WINDOWS_SIGN_COMMAND) { $defines += "-DSIGN_SCRIPT=$signScript" }
& $makensis -V2 @defines (Join-Path $PSScriptRoot 'installer.nsi')

Compress-Archive -Path $binary, $licenses -DestinationPath (Join-Path $dist "$name-portable.zip") -Force

Get-ChildItem $dist -Filter "$name*" | ForEach-Object { Write-Host $_.FullName }
