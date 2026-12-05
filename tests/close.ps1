# Closing the window must end the app: with no file, with a file, while the
# background index runs, during a search, and with a paragraph open for
# typing (typed into: the save prompt comes at once, and Discard closes).
# Also checks that the reading position is saved on close. Uses a release build and its own state folder.
#   powershell -ExecutionPolicy Bypass -File tests/close.ps1
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
$exe = Join-Path $root "target\release\edits.exe"
$corpus = Join-Path $root "corpus\files\synthetic"

Add-Type @"
using System; using System.Runtime.InteropServices;
public class CloseTest { [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l); }
"@

$env:EDITS_NO_SINGLE_INSTANCE = "1"
$failed = 0

function Test-Close([string]$name, [string]$file, [int]$settleMs, [string]$port, [switch]$agent, [string]$live) {
  $state = Join-Path ([IO.Path]::GetTempPath()) ("edits-close-" + [guid]::NewGuid())
  New-Item -ItemType Directory $state | Out-Null
  $env:EDITS_STATE_DIR = $state
  # Its own WebView2 browser: one shared with the reader's open edits would ignore the debugging port.
  $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $state "webview"
  # Its own agent pipe: never the reader's running app's.
  $env:EDITS_AGENT_PIPE = "edits-agent-close-" + [guid]::NewGuid()
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = if ($port) { "--remote-debugging-port=$port" } else { "" }
  $p = if ($file) { Start-Process -FilePath $exe -ArgumentList "`"$file`"" -PassThru } else { Start-Process -FilePath $exe -PassThru }
  Start-Sleep -Milliseconds $settleMs
  if ($port -and $live) {
    # Open a paragraph for typing over the DevTools protocol.
    node (Join-Path $PSScriptRoot "close-live.mjs") $port $live
  } elseif ($port) {
    # Start a search over the DevTools protocol, so it is running at close.
    node (Join-Path $PSScriptRoot "close-search.mjs") $port
  }
  $holder = $null
  if ($agent) {
    # An agent stays connected while the window closes.
    $ready = Join-Path $state "agent-ready.txt"
    $holder = Start-Process -FilePath "node" -ArgumentList "`"$(Join-Path $PSScriptRoot 'close-agent.mjs')`"", "`"$exe`"", $env:EDITS_AGENT_PIPE, "`"$ready`"" -PassThru -WindowStyle Hidden
    for ($i = 0; $i -lt 100 -and -not (Test-Path $ready); $i++) { Start-Sleep -Milliseconds 100 }
    if (-not (Test-Path $ready)) { "FAIL  $name  the agent never connected"; $script:failed++ }
  }
  $p.Refresh()
  $sent = Get-Date
  [CloseTest]::PostMessage($p.MainWindowHandle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null # WM_CLOSE, as the X button
  if ($live -eq "typed") {
    # The typed text makes the file unsaved: answer the prompt with Discard.
    node (Join-Path $PSScriptRoot "close-live.mjs") $port answer
    if ($LASTEXITCODE -ne 0) { "FAIL  $name  no save prompt"; $script:failed++ }
  }
  $exited = $p.WaitForExit(3000)
  $ms = [int]((Get-Date) - $sent).TotalMilliseconds
  $saved = $true
  if ($file) {
    $json = Join-Path $state "state.json"
    $saved = (Test-Path $json) -and ((Get-Content $json -Raw) -match [regex]::Escape((Split-Path $file -Leaf)))
  }
  if ($exited -and $saved) {
    "PASS  $name  (closed in $ms ms)"
  } else {
    "FAIL  $name  exited=$exited saved=$saved"
    $script:failed++
    if (-not $exited) { Stop-Process -Id $p.Id -Force }
  }
  if ($holder -and -not $holder.HasExited) { Stop-Process -Id $holder.Id -Force -ErrorAction SilentlyContinue }
  Remove-Item -Recurse -Force $state -ErrorAction SilentlyContinue
}

Test-Close "no file" $null 2500 $null
Test-Close "one file" (Join-Path $corpus "latin-text-20p.pdf") 2500 $null
Test-Close "large file, index running" (Join-Path $corpus "large-1000p-500mb.pdf") 2500 $null
Test-Close "search running" (Join-Path $corpus "latin-text-2000p.pdf") 2500 "9341"
# The agent pipe opens 1 s after the first page.
Test-Close "agent connected" (Join-Path $corpus "latin-text-20p.pdf") 3500 $null -agent
$word = Join-Path $root "corpus\files\word\report-calibri.pdf"
Test-Close "paragraph open" $word 2500 "9342" -live open
Test-Close "paragraph typed into" $word 2500 "9343" -live typed
Remove-Item Env:\WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS -ErrorAction SilentlyContinue
Remove-Item Env:\EDITS_AGENT_PIPE -ErrorAction SilentlyContinue
Remove-Item Env:\WEBVIEW2_USER_DATA_FOLDER -ErrorAction SilentlyContinue
if ($failed) { exit 1 }
