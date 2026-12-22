<#
.SYNOPSIS
  Install the built Falling Fast MSI, check what a user sees, then remove it.

.DESCRIPTION
  For a throwaway Windows machine (the msi CI job), run as administrator. It
  installs the MSI silently and checks:
  - Apps and features lists Falling Fast (an uninstall entry named Falling Fast, with
    its version and the uninstall command);
  - the Start menu entry "Falling Fast" opens the tray app in the install folder, and
    the tray app loads its whole window from there with no Qt on PATH, finds
    the installed brain and starts it;
  - the installed files are there, and the installed brain imports, with the
    parts of pywin32 that mcp uses;
  - bin\ is on the machine PATH, and fallingfast-brain.cmd and fallingfast-windows.exe
    found by name there are the installed ones;
  - `fallingfast` by name runs a dry run with the scripted fake model and a fake
    screen (no key, loopback only), and its brain stops with it;
  - removing it takes away the entry, the Start menu entry, the folder and the
    PATH entry.
  Both msiexec logs are written next to the MSI.

.EXAMPLE
  pwsh clients/windows/packaging/check-msi.ps1 -Msi clients/windows/packaging/out/FallingFast-0.3.0-x64.msi
#>
param(
  [Parameter(Mandatory = $true)] [string] $Msi,
  # Default: the version in the file name build-msi.ps1 gives it.
  [string] $Version = ""
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$Msi = (Resolve-Path -LiteralPath $Msi).Path
if (-not $Version) {
  if ((Split-Path -Leaf $Msi) -notmatch '^FallingFast-(\d+\.\d+\.\d+)-x64\.msi$') { throw "pass -Version: no version in the file name $Msi" }
  $Version = $Matches[1]
}
$Logs = Split-Path -Parent $Msi
$InstallDir = Join-Path $env:ProgramFiles "Falling Fast"
$Shortcut = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\Falling Fast.lnk"
$UninstallKeys = @(
  "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*",
  "HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*"
)

function Get-AppsEntry {
  @(Get-ItemProperty -Path $UninstallKeys -ErrorAction SilentlyContinue |
    Where-Object { $_.PSObject.Properties["DisplayName"] -and $_.DisplayName -ceq "Falling Fast" })
}

function Invoke-Msiexec([string[]] $Arguments) {
  $p = Start-Process -FilePath "msiexec.exe" -ArgumentList $Arguments -Wait -PassThru
  # 3010: done, a restart is needed to finish; 1641: done, a restart was started.
  if ($p.ExitCode -notin @(0, 3010, 1641)) { throw "msiexec $($Arguments -join ' ') exited with $($p.ExitCode)" }
}

if (Get-AppsEntry) { throw "Falling Fast is already installed on this machine; this check needs a clean one" }

Write-Host "install"
Invoke-Msiexec @("/i", "`"$Msi`"", "/qn", "/norestart", "/l*v", "`"$(Join-Path $Logs 'install.log')`"")

$Entry = @(Get-AppsEntry)
if ($Entry.Count -ne 1) { throw "Apps and features: expected one Falling Fast entry, found $($Entry.Count)" }
$Entry = $Entry[0]
if ($Entry.DisplayVersion -ne $Version) { throw "Apps and features: version $($Entry.DisplayVersion), expected $Version" }
if ($Entry.Publisher -ne "Falling Fast") { throw "Apps and features: publisher '$($Entry.Publisher)'" }
if (-not ($Entry.UninstallString -match "MsiExec\.exe")) { throw "Apps and features: no uninstall command ($($Entry.UninstallString))" }
Write-Host "Apps and features: $($Entry.DisplayName) $($Entry.DisplayVersion)"

foreach ($f in @("app\fallingfast-tray.exe", "app\uv.exe", "app\licenses\QT.txt", "fallingfast.cmd", "fallingfast-brain.cmd", "bin\fallingfast-brain.cmd", "bin\fallingfast.cmd", "bin\fallingfast-windows.exe", "brain\launch.py", "brain\python\python.exe", "LICENSE.txt")) {
  if (-not (Test-Path -LiteralPath (Join-Path $InstallDir $f))) { throw "missing after install: $f" }
}

# What a user types in a new CMD window finds both commands on PATH (public
# #1105: fallingfast-brain.cmd was only in the install folder, not on PATH). A new
# terminal reads PATH from the registry; this process still has the old one.
# The installer adds bin\ to the machine PATH (System="yes"), and the
# uninstall takes it away again (public #1131).
function Get-MachinePathEntries {
  @(([Environment]::GetEnvironmentVariable("Path", "Machine") + "") -split ";" |
    Where-Object { $_ } | ForEach-Object { $_.TrimEnd("\") })
}
$BinDir = Join-Path $InstallDir "bin"
if ((Get-MachinePathEntries) -notcontains $BinDir) { throw "machine PATH is missing $BinDir" }
# cmd.exe and where.exe look in the current folder before PATH: run from one
# with no launcher in it, so only the installed copy can answer (public #1131).
Push-Location -LiteralPath $env:TEMP
$OldPath = $env:Path
$env:Path = [Environment]::GetEnvironmentVariable("Path", "Machine") + ";" + [Environment]::GetEnvironmentVariable("Path", "User")
try {
  foreach ($Name in @("fallingfast-brain.cmd", "fallingfast-windows.exe")) {
    $Found = @(& where.exe $Name 2>$null)
    if ($LASTEXITCODE -ne 0 -or -not $Found) { throw "$Name is not on PATH after install" }
    $Want = Join-Path $BinDir $Name
    if ($Found[0].Trim() -ne $Want) { throw "$Name resolves to '$($Found[0])', expected '$Want'" }
    Write-Host "on PATH: $Name -> $($Found[0])"
  }
  # By name, through the bin\ launcher, to the brain: it answers --help.
  $Help = & cmd.exe /d /c "fallingfast-brain.cmd --help" | Out-String
  if ($LASTEXITCODE -ne 0 -or $Help -notmatch "usage") { throw "fallingfast-brain.cmd --help by name failed: $Help" }
  Write-Host "fallingfast-brain.cmd by name: starts the brain"
  # The whole chain by name: launcher, brain, client. Fake model, fake screen.
  $Fake = @{ FALLINGFAST_PROVIDER = "fake:demo"; FALLINGFAST_DECIDER = "fake"; FALLINGFAST_STT = "fake:search" }
  $OldFake = @{}
  foreach ($Key in $Fake.Keys) {
    $OldFake[$Key] = [Environment]::GetEnvironmentVariable($Key)
    [Environment]::SetEnvironmentVariable($Key, $Fake[$Key])
  }
  try {
    # Results go to stdout; the brain's log (stderr) stays in the job log.
    $Run = & cmd.exe /d /c 'fallingfast.cmd --fake --text "show me a dry run" --seconds 30' | Out-String
    if ($LASTEXITCODE -ne 0) { throw "fallingfast by name exited $LASTEXITCODE`: $Run" }
    if ($Run -notmatch "say: This is a dry run") { throw "fallingfast by name did not finish the dry run: $Run" }
  } finally {
    foreach ($Key in $OldFake.Keys) { [Environment]::SetEnvironmentVariable($Key, $OldFake[$Key]) }
  }
  Start-Sleep -Seconds 1
  $Tcp = New-Object System.Net.Sockets.TcpClient
  $Open = try { $Tcp.Connect("127.0.0.1", 8765); $true } catch { $false } finally { $Tcp.Dispose() }
  if ($Open) { throw "the brain is still running after fallingfast exited" }
  Write-Host "fallingfast by name: a dry run with the fake model, and its brain stopped"
} finally {
  $env:Path = $OldPath
  Pop-Location
}
# The launchers keep CRLF line ends (cmd can miss a goto label in LF-only files).
$Launcher = [IO.File]::ReadAllText((Join-Path $InstallDir "fallingfast.cmd"))
if ($Launcher -match "[^\r]`n") { throw "fallingfast.cmd was installed with LF-only line ends" }

if (-not (Test-Path -LiteralPath $Shortcut)) { throw "no Start menu entry at $Shortcut" }
$Link = (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut)
$Want = Join-Path $InstallDir "app\fallingfast-tray.exe"
if ($Link.TargetPath -ne $Want) { throw "the Start menu entry points at '$($Link.TargetPath)', expected '$Want'" }
Write-Host "Start menu: Falling Fast -> $($Link.TargetPath)"

# As on a PC without Qt: only Windows' own folders on PATH, no Qt variables.
$OldPath = $env:Path
$OldData = $env:APPDATA, $env:LOCALAPPDATA
$QtVars = @(Get-ChildItem env: | Where-Object { $_.Name -match '^(QT_|QML|Qt6_)' })
$TrayOut = Join-Path $Logs "tray.log"
try {
  $env:Path = "$env:SystemRoot\System32;$env:SystemRoot"
  $QtVars | ForEach-Object { Remove-Item -LiteralPath "env:$($_.Name)" }
  $Tray = Start-Process -FilePath $Want -ArgumentList "--self-test" -PassThru -WorkingDirectory $env:TEMP `
    -RedirectStandardOutput $TrayOut -RedirectStandardError "$TrayOut.err"
  $null = $Tray.Handle  # or ExitCode stays empty
  if (-not $Tray.WaitForExit(60000)) { $Tray.Kill(); throw "the installed tray app did not finish its self-test" }
  Get-Content -LiteralPath $TrayOut, "$TrayOut.err" | ForEach-Object { Write-Host "  $_" }
  if ($Tray.ExitCode -ne 0) { throw "the installed tray app failed its self-test ($($Tray.ExitCode))" }
  # The real app: its brain is listening soon after, and goes when it goes.
  # Its own settings folder, with the demo model: without a key it waits for one.
  $Data = Join-Path $Logs "tray-data"
  New-Item -ItemType Directory -Force (Join-Path $Data "FallingFast") | Out-Null
  Set-Content -LiteralPath (Join-Path $Data "FallingFast\tray.toml") -Value 'provider = "Demo"' -Encoding ascii
  $env:APPDATA = $Data
  $env:LOCALAPPDATA = $Data
  $Tray = Start-Process -FilePath $Want -PassThru -WorkingDirectory $env:TEMP
  $Up = $false
  foreach ($i in 1..120) {
    if ($Tray.HasExited) { throw "the installed tray app stopped by itself ($($Tray.ExitCode))" }
    $Tcp = New-Object System.Net.Sockets.TcpClient
    try { $Tcp.Connect("127.0.0.1", 8765); $Up = $true } catch { } finally { $Tcp.Dispose() }
    if ($Up) { break }
    Start-Sleep -Milliseconds 500
  }
  if (-not $Up) {
    $Tray.Kill()
    Get-ChildItem -LiteralPath (Join-Path $Data "FallingFast") -Filter "*.log" | ForEach-Object { Get-Content -LiteralPath $_.FullName -Tail 40 | ForEach-Object { Write-Host "  $_" } }
    throw "the installed tray app did not start its brain"
  }
  $Tray.Kill()
  $null = $Tray.WaitForExit(10000)
  Start-Sleep -Seconds 2
  if (Get-Process -Name python -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$InstallDir*" }) { throw "the brain outlived the tray app" }
} finally {
  $env:Path = $OldPath
  $env:APPDATA, $env:LOCALAPPDATA = $OldData
  $QtVars | ForEach-Object { Set-Item -LiteralPath "env:$($_.Name)" -Value $_.Value }
}
Write-Host "tray app: loads from the install folder, starts the installed brain, and takes it down with it"

$Python = Join-Path $InstallDir "brain\python\python.exe"
& $Python -I -B -c "import fallingfast.cli, pywintypes, win32api, win32con, win32job, mcp.os.win32.utilities; print('installed brain imports')"
if ($LASTEXITCODE -ne 0) { throw "the installed brain does not import" }

Write-Host "uninstall"
Invoke-Msiexec @("/x", "`"$Msi`"", "/qn", "/norestart", "/l*v", "`"$(Join-Path $Logs 'uninstall.log')`"")
if (Get-AppsEntry) { throw "Apps and features still lists Falling Fast after uninstall" }
if (Test-Path -LiteralPath $Shortcut) { throw "the Start menu entry is still there after uninstall" }
if (Test-Path -LiteralPath $InstallDir) { throw "$InstallDir is still there after uninstall" }
if ((Get-MachinePathEntries) -contains $BinDir) { throw "machine PATH still has $BinDir after uninstall" }
Write-Host "install check: PASS"
