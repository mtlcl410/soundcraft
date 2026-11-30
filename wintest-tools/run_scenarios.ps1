# #1737 ring fix: monitor round trip per scenario (TEST ONLY). Each launch runs under the audio lock.
# usage: .\run_scenarios.ps1 -Exe <soundcraft.exe> -Out <results dir> [-Only a,b,c,d,e,f,g]
# Reads SC_SYSTEM / SC_DEV / SC_IN / SC_RECONNECTS / SC_PRECONFIG from the environment (see WINDOWS-STEPS.md).
param([string]$Exe, [string]$Out, [string[]]$Only = @("a","b","c","d","e","f","g"))
$H = "$env:USERPROFILE\sc-smoke\helpers"; $py = "$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T = Split-Path -Parent $MyInvocation.MyCommand.Path
function Run($name, [string[]]$a) {
  $o = Join-Path $Out $name
  Write-Host "$(Get-Date -Format HH:mm:ss) $o $a"
  & $py $H\audio_lock.py $py $T\mon_ring.py $Exe $o @a | Out-Null
  Select-String -Path "$o\result.txt" -Pattern '"case"|MANUAL-RECONNECT|INPUT-DEAD' | ForEach-Object { "  " + $_.Line.Substring(0, [Math]::Min(200, $_.Line.Length)) }
}
foreach ($s in $Only) { switch ($s) {
  "a" { foreach ($r in 1,2,3) { foreach ($b in 64,128,256,1024) { Run "a-launch\b$b-r$r" @("$b","base") } } }
  "b" { foreach ($b in 64,128,256,1024) { Run "b-reapply\b$b" @("$b","base","reapply","reapply","reapply") } }
  "c" { foreach ($r in 1,2) { Run "c-buffer\r$r" @("256","base","buf:64","buf:1024") } }
  "d" { Run "d-rate\b256" @("256","base","rate:44100","rate:48000") }
  "e" { Run "e-reconnect\b256" @("256","base","reconnect","reconnect") }
  "f" { $c = @("256","base"); foreach ($i in 1..10) { $c += @("wait:47","base") }; Run "f-10min\b256" $c }
  "g" { Run "g-heavy\b256" @("256","--heavy=16","base","reapply") }
} }
