<#
.SYNOPSIS
  Build the tray app and put it, with everything it needs, in <Stage>\app.

.DESCRIPTION
  Called by build-msi.ps1. app\ holds:
  - fallingfast-tray.exe (release), which finds the brain in ..\brain\python;
  - the Qt libraries, plugins and QML modules it uses, by Qt's windeployqt.
    Not FFmpeg: the app records speech, it plays and decodes no media;
  - Microsoft's Visual C++ runtime DLLs from the redistributable folder of
    Visual Studio, next to the app, so a clean Windows can start it;
  - uv.exe (pinned wheel from PyPI, SHA-256 below), which installs Dexter;
  - the license texts.
  Then every program and library in app\ is read: each DLL it needs must be
  there or be part of Windows (scripts\ci\check_msi.py closure).
#>
param(
  [Parameter(Mandatory = $true)] [string] $Root,
  [Parameter(Mandatory = $true)] [string] $Stage,
  [Parameter(Mandatory = $true)] [string] $HostPython,
  # The Qt kit, e.g. C:\Qt\6.10.2\msvc2022_64 (install-qt-action sets QT_ROOT_DIR).
  [string] $QtDir = $env:QT_ROOT_DIR,
  [string] $UvUrl = "https://files.pythonhosted.org/packages/c6/3b/0c1e2fe29bb0d87f6ba80b278c70f1d6b773646b548c56e8c99c5e48ac4c/uv-0.13.15-py3-none-win_amd64.whl",
  [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $UvSha256 = "6183584b554ee33119f58fde4fb7b30bbabc31515a8b4f6bcc7933dc9810c97b"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

if (-not $QtDir) { throw "no Qt: pass -QtDir or set QT_ROOT_DIR (Qt 6.10.2, msvc2022_64, with qtmultimedia, qtspeech and qtshadertools)" }
$Deploy = Join-Path $QtDir "bin\windeployqt.exe"
if (-not (Test-Path -LiteralPath $Deploy)) { throw "no windeployqt.exe in $QtDir\bin" }
$App = Join-Path $Stage "app"
$Out = Split-Path -Parent $Stage
$Tray = Join-Path $Root "clients\tray"
New-Item -ItemType Directory -Force -Path $App, (Join-Path $App "licenses") | Out-Null

# Build-machine paths stay out, as in the client: Rust's by remapping, those of
# the generated C++ files by /d1trimfile (what __FILE__ says).
$CargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME ".cargo" }
$Before = @{ RUSTFLAGS = $env:RUSTFLAGS; CXXFLAGS = $env:CXXFLAGS; QMAKE = $env:QMAKE }
try {
  $env:RUSTFLAGS = "--remap-path-prefix=$Root=fallingfast --remap-path-prefix=$CargoHome=cargo"
  $env:CXXFLAGS = "/d1trimfile:$Root\"
  $env:QMAKE = Join-Path $QtDir "bin\qmake.exe"
  cargo build --locked --release --manifest-path (Join-Path $Tray "Cargo.toml")
  if ($LASTEXITCODE -ne 0) { throw "the tray app did not build" }
} finally {
  foreach ($Name in $Before.Keys) { [Environment]::SetEnvironmentVariable($Name, $Before[$Name]) }
}
$Exe = Join-Path $App "fallingfast-tray.exe"
Copy-Item -LiteralPath (Join-Path $Tray "target\release\fallingfast-tray.exe") -Destination $Exe

# Without qml\tests, or the QtTest module would ship.
$Qml = Join-Path $Out "tray-qml"
if (Test-Path -LiteralPath $Qml) { Remove-Item -LiteralPath $Qml -Recurse -Force }
New-Item -ItemType Directory -Path $Qml | Out-Null
Copy-Item -Path (Join-Path $Tray "qml\*.qml") -Destination $Qml
& $Deploy --release --qmldir $Qml --no-translations --no-compiler-runtime --no-ffmpeg --exclude-plugins ffmpegmediaplugin --skip-plugin-types qmltooling --no-opengl-sw $Exe
if ($LASTEXITCODE -ne 0) { throw "windeployqt failed" }
Remove-Item -LiteralPath $Qml -Recurse -Force

# The files Microsoft lists as redistributable next to an app, nothing from System32.
$VsWhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
$Vs = (& $VsWhere -latest -products * -property installationPath | Select-Object -First 1)
if (-not $Vs) { throw "no Visual Studio with the C++ tools found" }
$Crt = @(Get-ChildItem -Path (Join-Path $Vs "VC\Redist\MSVC\*\x64\Microsoft.VC14*.CRT") -Directory | Sort-Object { [version] $_.Parent.Parent.Name })
if (-not $Crt) { throw "no Visual C++ redistributable folder in $Vs" }
Write-Host "Visual C++ runtime: $($Crt[-1].Parent.Parent.Name)"
Copy-Item -Path (Join-Path $Crt[-1].FullName "*.dll") -Destination $App

$Wheel = Join-Path $Out "uv.zip"
Invoke-WebRequest -Uri $UvUrl -OutFile $Wheel -UseBasicParsing
$Actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $Wheel).Hash
if ($Actual -ne $UvSha256.ToUpperInvariant()) { throw "the uv wheel's SHA-256 is $Actual, expected $UvSha256" }
$Uv = Join-Path $Out "uv"
if (Test-Path -LiteralPath $Uv) { Remove-Item -LiteralPath $Uv -Recurse -Force }
Expand-Archive -LiteralPath $Wheel -DestinationPath $Uv
Copy-Item -Path (Join-Path $Uv "uv-*.data\scripts\uv.exe") -Destination $App
foreach ($File in Get-ChildItem -Path (Join-Path $Uv "uv-*.dist-info") -Recurse -File -Filter "LICENSE*") {
  Copy-Item -LiteralPath $File.FullName -Destination (Join-Path $App "licenses\uv-$($File.Name).txt")
}

Copy-Item -Path (Join-Path $PSScriptRoot "licenses\*.txt") -Destination (Join-Path $App "licenses")
Copy-Item -LiteralPath (Join-Path $Tray "THIRD_PARTY_NOTICES.md") -Destination (Join-Path $App "licenses\THIRD_PARTY_NOTICES.txt")

& $HostPython -I (Join-Path $Root "scripts\ci\check_msi.py") closure $App
if ($LASTEXITCODE -ne 0) { throw "the tray app needs files that are not in the package (see above)" }
$Size = (Get-ChildItem -LiteralPath $App -Recurse -File | Measure-Object Length -Sum).Sum / 1MB
Write-Host ("tray app: {0:N0} MB" -f $Size)
