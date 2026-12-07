# Fails when the NSIS installer is over PRD 7's 60 MB cap (decimal MB).
#
#   ./scripts/check-installer-size.ps1 [-Dir PATH] [-Max BYTES]
#
# Looks at every *-setup.exe in Dir (default: target/release/bundle/nsis).
# The installer build script runs it after each build (run that before
# tagging a release); the release workflow runs it after publishing, to report.

param(
  [string]$Dir = (Join-Path $PSScriptRoot "..\target\release\bundle\nsis"),
  [long]$Max = 60000000
)

$ErrorActionPreference = "Stop"
$found = @(Get-ChildItem $Dir -Filter "*-setup.exe" -ErrorAction SilentlyContinue)
if ($found.Count -eq 0) { throw "No *-setup.exe in $Dir" }
$over = $false
foreach ($f in $found) {
  $left = $Max - $f.Length
  if ($left -ge 0) {
    "{0}: {1:N0} bytes ({2:N2} MB), {3:N0} bytes under the cap" -f $f.Name, $f.Length, ($f.Length / 1e6), $left
  } else {
    "{0}: {1:N0} bytes ({2:N2} MB), over the cap of {3:N0} bytes by {4:N0} bytes" -f $f.Name, $f.Length, ($f.Length / 1e6), $Max, -$left
    $over = $true
  }
}
if ($over) { exit 1 }
exit 0
