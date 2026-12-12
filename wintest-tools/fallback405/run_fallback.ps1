# #405 renderer fallback run (TEST ONLY). Run from the repo root in a normal (non-elevated) PowerShell on the unlocked
# console desktop. Assumes the input-language setup in WINDOWS-STEPS-FALLBACK.md is done (en-US present, zh-Hant-TW first).
param(
    [string]$Dir = "E:\soundcraft2026\results\fallback-405"
)
$ErrorActionPreference = "Stop"
$py = "wintest-tools\fallback405\fallback405.py"
$Main = Join-Path $Dir "sc-main.exe"
$Fix = Join-Path $Dir "sc-fix.exe"
$Diag = Join-Path $Dir "sc-diag.exe"
$Out = Join-Path $Dir "runs"
New-Item -ItemType Directory -Force $Out | Out-Null
$stamp = Get-Date -Format "HHmmss"

# 1. Start cost: 5 starts each, main / fix / main / fix (two rounds, so drift shows).
foreach ($round in 1, 2) {
    python $py starts --exe $Main --out (Join-Path $Out "starts-main-$round-$stamp") --n 5
    python $py starts --exe $Fix  --out (Join-Path $Out "starts-fix-$round-$stamp")  --n 5
}

# 2. Cases. A = normal start (fix exe), L = forced "no hardware DX12" (GL), W = forced GL failure (WARP + notice),
#    E = WGPU_BACKEND=dx12, A2 = diag exe with no variable (noise floor of the pixel diff, and proof the diag is inert).
$runs = @(
    @{ exe = $Fix;  r = "auto";    d = "A-auto-$stamp";     ime = $false },
    @{ exe = $Diag; r = "diagcpu"; d = "L-diagcpu-$stamp";  ime = $true  },
    @{ exe = $Diag; r = "glfail";  d = "W-glfail-$stamp";   ime = $false },
    @{ exe = $Fix;  r = "envdx12"; d = "E-envdx12-$stamp";  ime = $false },
    @{ exe = $Diag; r = "auto";    d = "A2-diagexe-$stamp"; ime = $false }
)
foreach ($x in $runs) {
    $runArgs = @("run", "--exe", $x.exe, "--renderer", $x.r, "--out", (Join-Path $Out $x.d), "--tag", $x.d)
    if (-not $x.ime) { $runArgs += "--no-ime" }
    python $py @runArgs
    Start-Sleep 5
}

$A = Join-Path $Out "A-auto-$stamp"
foreach ($other in @("L-diagcpu-$stamp", "W-glfail-$stamp", "E-envdx12-$stamp", "A2-diagexe-$stamp")) {
    foreach ($mode in @("dark", "light")) {
        $b = Join-Path $Out $other
        $res = python $py diff (Join-Path $A "shot-$mode.png") (Join-Path $b "shot-$mode.png") --out (Join-Path $b "diff-vs-A-$mode.png")
        "$other $mode vs A: $res" | Tee-Object -Append (Join-Path $Out "diffs-$stamp.txt")
    }
}
python $py summary $Out | Tee-Object (Join-Path $Out "summary-$stamp.md")
