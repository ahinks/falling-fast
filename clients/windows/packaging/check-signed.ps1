<#
.SYNOPSIS
  Fail unless the MSI and our two programs inside it are signed, by one signer, with a time stamp.

.EXAMPLE
  pwsh clients/windows/packaging/check-signed.ps1 -Msi out/FallingFast-windows-x64.msi
#>
param([Parameter(Mandatory = $true)] [string] $Msi)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Msi = (Resolve-Path -LiteralPath $Msi).Path
$Files = Join-Path ([IO.Path]::GetTempPath()) ("falling-fast-" + [Guid]::NewGuid())
# /a only unpacks: nothing is installed.
$Run = Start-Process msiexec.exe -Wait -PassThru -ArgumentList "/a `"$Msi`" /qn TARGETDIR=`"$Files`""
if ($Run.ExitCode -ne 0) { throw "msiexec /a ended with $($Run.ExitCode)" }
try {
  $Ours = @($Msi)
  foreach ($Name in @("fallingfast-tray.exe", "fallingfast-windows.exe")) {
    $Found = @(Get-ChildItem -LiteralPath $Files -Recurse -File -Filter $Name)
    if ($Found.Count -ne 1) { throw "$Name is in the MSI $($Found.Count) times" }
    $Ours += $Found[0].FullName
  }
  $Signers = @()
  foreach ($File in $Ours) {
    $Signed = Get-AuthenticodeSignature -LiteralPath $File
    if ($Signed.Status -ne "Valid") { throw "$File is not signed: $($Signed.Status) $($Signed.StatusMessage)" }
    # Without a time stamp a signature ends with its certificate.
    if (-not $Signed.TimeStamperCertificate) { throw "$File has no time stamp" }
    $Signers += $Signed.SignerCertificate.Subject
    Write-Host "signed: $(Split-Path -Leaf $File) by $($Signed.SignerCertificate.Subject)"
  }
  if (@($Signers | Sort-Object -Unique).Count -ne 1) { throw "more than one signer" }
} finally {
  Remove-Item -LiteralPath $Files -Recurse -Force -ErrorAction SilentlyContinue
}
