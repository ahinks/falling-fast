<#
.SYNOPSIS
  Pack out\stage and out\license.rtf into out\FallingFast-<version>-x64.msi.

.DESCRIPTION
  The last step of build-msi.ps1. The release's signing job runs it alone, on
  the files that job built, after it signed our two programs: a program signed
  after packing would be signed on the outside only.
#>
param(
  [Parameter(Mandatory = $true)] [string] $Version,
  [string] $WixVersion = "5.0.2"
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Here = $PSScriptRoot
$Out = Join-Path $Here "out"
$Stage = Join-Path $Out "stage"
$LicenseRtf = Join-Path $Out "license.rtf"
foreach ($Need in @($Stage, $LicenseRtf)) {
  if (-not (Test-Path -LiteralPath $Need)) { throw "$Need is missing: run build-msi.ps1" }
}

Write-Host "5/5 MSI (WiX $WixVersion)"
# Keep each pin in its own directory so changing -WixVersion or building
# another release cannot silently reuse the previous wix.exe.
$Tools = Join-Path $Out ("tools\wix-" + [Uri]::EscapeDataString($WixVersion))
if (-not (Test-Path -LiteralPath (Join-Path $Tools "wix.exe"))) {
  dotnet tool install --tool-path $Tools wix --version $WixVersion
  if ($LASTEXITCODE -ne 0) { throw "cannot install WiX $WixVersion" }
}
$Wix = Join-Path $Tools "wix.exe"
$Msi = Join-Path $Out "FallingFast-$Version-x64.msi"
# The UI extension (license, progress and last pages), pinned to the WiX
# version, in a cache under out\ (wix reads .wix\extensions in the current
# folder) so no extension from this machine's global cache is used.
$UiExt = "WixToolset.UI.wixext/$WixVersion"
Push-Location -LiteralPath $Out
try {
  & $Wix extension add $UiExt
  if ($LASTEXITCODE -ne 0) { throw "cannot add $UiExt" }
  & $Wix build (Join-Path $Here "FallingFast.wxs") -arch x64 -ext $UiExt `
    -d "Version=$Version" -d "StageDir=$Stage" -d "LicenseRtf=$LicenseRtf" -o $Msi
  if ($LASTEXITCODE -ne 0) { throw "wix build failed" }
} finally {
  Pop-Location
}
