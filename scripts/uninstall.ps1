<#
.SYNOPSIS
Remove streamtap for the current user on Windows, from a checkout.

.DESCRIPTION
Runs the installed program as "streamtap-app.exe --uninstall --yes", which does the work and has the
checks (desktop/crates/streamtap-app/src/uninstall.rs): it refuses while streamtap runs, in an elevated
session and in a Claude session, removes what the install made, and keeps the registration of another
copy. This script only finds the program; the release zip does not hold it. Settings > Apps runs the
same command and asks first, in a window.

Your settings and pairings stay unless you ask: -RemoveData is the program's --remove-data. It says
first what goes, takes only the files the app makes, and never a capture. The data goes together with
the program: once streamtap is removed there is nothing here that removes data.

.PARAMETER RemoveData
Also remove the app's own files: settings, token, pairings, host manifests, WebView cache.

.PARAMETER AllowElevated
Remove although the session is elevated (for a build machine).

.PARAMETER InstallDir
The install folder (default $env:STREAMTAP_INSTALL_DIR, else %LOCALAPPDATA%\streamtap).

.EXAMPLE
.\scripts\uninstall.ps1
.\scripts\uninstall.ps1 -RemoveData
#>
[CmdletBinding()]
param(
    [switch] $RemoveData,
    [switch] $AllowElevated,
    [string] $InstallDir = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (-not $InstallDir) { $InstallDir = $env:STREAMTAP_INSTALL_DIR }
if (-not $InstallDir) { $InstallDir = Join-Path $env:LOCALAPPDATA 'streamtap' }
$app = Join-Path $InstallDir 'bin\streamtap-app.exe'
if (-not (Test-Path -LiteralPath $app -PathType Leaf)) {
    Write-Output "streamtap is not installed for this user (no $app), nothing to do"
    if ($RemoveData) { Write-Output 'no data was removed: the installed program does that' }
    return
}

$options = @('--uninstall', '--yes')
if ($RemoveData) { $options += '--remove-data' }
if ($AllowElevated) { $options += '--allow-elevated' }
# Through a pipe PowerShell waits for a window program and gets its exit code. Windows PowerShell 5.1
# makes an error of each line on stderr: they are only text here.
$ErrorActionPreference = 'Continue'
& $app @options 2>&1 | ForEach-Object { "$_" }
$code = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
if ($code -ne 0) { throw "uninstall.ps1: streamtap was not removed (exit code $code)" }
