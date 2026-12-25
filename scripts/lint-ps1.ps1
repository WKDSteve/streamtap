<#
.SYNOPSIS
  PSScriptAnalyzer over the PowerShell scripts of scripts/, the same locally (.testing.lua) and in the CI.
.DESCRIPTION
  Exit 0: no finding (or, with -Changed, nothing to check); 1: findings; 3: the module cannot be loaded on this machine,
  so nothing was checked. Only -Install (the CI) installs it.
.PARAMETER Changed
  Check only when a .ps1 was changed: since origin/main, in the last commit or in the working tree. When git cannot
  say, it checks.
.PARAMETER Install
  Install the module when the pinned version cannot be loaded. Not every time: runners of one machine share the module
  folder, and writing it again while another job uses it breaks that job (testing-desktop, run 43650895614).
#>
param([switch]$Changed, [switch]$Install, [string]$Version = '1.24.0')
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$checked = @('scripts')
$severity = 'Error', 'Warning'

function Test-ScriptChange {
  foreach ($range in @(@('origin/main...HEAD'), @('HEAD~1', 'HEAD'), @('HEAD'))) {
    $files = git -C $root diff --name-only @range -- '*.ps1' 2>$null
    if ($LASTEXITCODE -ne 0 -or $files) { return $true }
  }
  $new = git -C $root ls-files --others --exclude-standard -- '*.ps1' 2>$null
  return ($LASTEXITCODE -ne 0 -or [bool]$new)
}

# Loading is the test, not the listing: a copy with a file missing is still listed. By version: autoloading would take the
# newest copy, not the pinned one.
function Test-Analyzer {
  try {
    Import-Module PSScriptAnalyzer -RequiredVersion $Version -ErrorAction Stop
    return $true
  } catch {
    return $false
  }
}

if ($Changed -and -not (Test-ScriptChange)) {
  Write-Output 'n/a  no PowerShell script was changed'
  exit 0
}
$loaded = Test-Analyzer
# The gallery is down now and then: a download is tried a few times.
for ($try = 1; $Install -and -not $loaded -and $try -le 3; $try++) {
  try {
    Install-Module PSScriptAnalyzer -RequiredVersion $Version -Scope CurrentUser -Force -ErrorAction Stop
  } catch {
    if ($try -eq 3) { throw }
    Start-Sleep -Seconds (20 * $try)
  }
  $loaded = Test-Analyzer
}
if (-not $loaded) {
  Write-Output "n/a  PSScriptAnalyzer $Version cannot be loaded on this machine; the scripts were not checked"
  exit 3
}
$found = @(foreach ($path in $checked) {
    Invoke-ScriptAnalyzer -Path (Join-Path $root $path) -Recurse -Severity $severity
  })
$found | Format-Table RuleName, ScriptName, Line, Message -AutoSize -Wrap | Out-String -Width 160 | Write-Output
Write-Output "$($found.Count) finding(s)"
if ($found) { exit 1 }
