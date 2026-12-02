# ASIO4ALL scenario table for one head (TEST ONLY; asio-auto2: S3 x2 and S3x first). Unattended; never sends a Reconnect as a recovery.
# usage: .\run_head.ps1 -Exe <fixed ASIO4ALL host exe> -Out <results dir for this head> -Label <head name>
#          -HostDir <folder with restore.ps1 / verify.ps1> -Smoke <run_smoke_win.py> -Py <python.exe>
#          [-Lock <audio_lock.py>] [-Only S0,S1,...] [-S1Launches 3]
# Each scenario is a fresh launch. Environment: SC_SYSTEM, SC_DEV, SC_IN (see WINDOWS-STEPS-SCENARIOS.md).
param([string]$Exe, [string]$Out, [string]$Label, [string]$HostDir, [string]$Smoke, [string]$Py,
      [string]$Lock = "", [string[]]$Only = @("S3","S3x","S0","S1","S2","S4","S5","S7","S6"), [int]$S1Launches = 3)
$ErrorActionPreference = "Continue"
$T = Split-Path -Parent $MyInvocation.MyCommand.Path
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Main = Join-Path $Out "run.log"
function Say($s) { $l = "$(Get-Date -Format HH:mm:ss) $s"; Write-Host $l; Add-Content -Path $Main -Value $l }
function RestoreVerify($when) {
  $f = Join-Path $Out "profile-$when.txt"
  & "$HostDir\restore.ps1" *>&1 | Out-File -Append $f
  $global:LASTEXITCODE = 0
  & "$HostDir\verify.ps1" *>&1 | Out-File -Append $f
  $code = $LASTEXITCODE
  $failed = ($code -ne 0) -or (Select-String -Path $f -Pattern '\bFAIL' -Quiet)
  Say "profile $when restore+verify: exit $code, $(if ($failed) { 'FAILED' } else { 'ok' }) (see $f)"
  return (-not $failed)
}
function Check25($when) {
  $d = Join-Path $Out "smoke25-$when"
  if ($Lock) { & $Py $Lock $Py $Smoke $Exe $d --system ASIO --device "ASIO4ALL" --name "$Label check25 $when" --only 25 *>&1 | Out-File (Join-Path $Out "smoke25-$when.txt") }
  else       { & $Py $Smoke $Exe $d --system ASIO --device "ASIO4ALL" --name "$Label check25 $when" --only 25 *>&1 | Out-File (Join-Path $Out "smoke25-$when.txt") }
  Say "check 25 $when: $((Select-String -Path (Join-Path $Out "smoke25-$when.txt") -Pattern '\b25\b.*(PASS|FAIL|SKIP)' | Select-Object -Last 1).Line)"
}
function Scen($run, [string[]]$a) {
  $o = Join-Path $Out $run
  Say "$run $a"
  if ($Lock) { & $Py $Lock $Py "$T\scen.py" $Exe $o @a *>&1 | Out-File (Join-Path $Out "$run.console.txt") }
  else       { & $Py "$T\scen.py" $Exe $o @a *>&1 | Out-File (Join-Path $Out "$run.console.txt") }
  $v = Select-String -Path "$o\log.txt" -Pattern '^VERDICT' -ErrorAction SilentlyContinue | Select-Object -Last 1
  Say "  $($v.Line)"
  Start-Sleep -Seconds 3
}
Say "head $Label exe $Exe"
if (-not (RestoreVerify "before")) { Say "verify FAILED: stop (no ASIO4ALL result is valid without the profile)"; exit 2 }
Check25 "before"
foreach ($s in $Only) { switch ($s) {
  "S0" { foreach ($r in 1,2,3) { Scen "S0-r$r" @("S0") } }
  "S1" { foreach ($r in 1..$S1Launches) { foreach ($b in 64,128,256,512,1024) { Scen "S1-b$b-r$r" @("S1","$b") } } }
  "S2" { Scen "S2" @("S2") }
  "S3" { foreach ($r in 1,2) { Scen "S3-r$r" @("S3") } }
  "S3x" { Scen "S3x-44100" @("S3x","44100"); Scen "S3x-48000" @("S3x","48000") }
  "S4" { Scen "S4" @("S4") }
  "S5" { Scen "S5" @("S5") }
  "S6" { Scen "S6" @("S6","20","10") }
  "S7" { Scen "S7" @("S7","120") }
} }
Check25 "after"
RestoreVerify "after" | Out-Null
& $Py "$T\summarize.py" (Split-Path -Parent $Out) (Split-Path -Leaf $Out) | Out-File -Encoding utf8 (Join-Path $Out "summary.md")
Say "done: $Out\summary.md"
