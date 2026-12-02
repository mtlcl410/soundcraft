# #405 glow run (TEST ONLY). Run from the repo root in a normal (non-elevated) PowerShell on the unlocked console
# desktop. Assumes the input-language setup in WINDOWS-STEPS-GLOW.md is done (en-US present, zh-Hant-TW first).
param(
    [string]$Exe = "E:\soundcraft2026\results\glow-405\sc-glow.exe",
    [string]$Out = "E:\soundcraft2026\results\glow-405\runs"
)
$ErrorActionPreference = "Stop"
$py = "wintest-tools\glow405\glow405.py"
New-Item -ItemType Directory -Force $Out | Out-Null
$stamp = Get-Date -Format "HHmmss"

# Order: DX12, glow, wgpu-GL, then DX12 again (screenshots only: the run-to-run noise floor of the pixel diff).
$runs = @(
    @{ r = "dx12"; d = "A-dx12-$stamp";  ime = $true },
    @{ r = "glow"; d = "G-glow-$stamp";  ime = $true },
    @{ r = "gl";   d = "L-gl-$stamp";    ime = $true },
    @{ r = "dx12"; d = "A2-dx12-$stamp"; ime = $false }
)
foreach ($x in $runs) {
    $runArgs = @("run", "--exe", $Exe, "--renderer", $x.r, "--out", (Join-Path $Out $x.d), "--tag", $x.d)
    if (-not $x.ime) { $runArgs += "--no-ime" }
    python $py @runArgs
    Start-Sleep 5
}

$A = Join-Path $Out "A-dx12-$stamp"
foreach ($other in @("G-glow-$stamp", "L-gl-$stamp", "A2-dx12-$stamp")) {
    foreach ($mode in @("dark", "light")) {
        $b = Join-Path $Out $other
        $res = python $py diff (Join-Path $A "shot-$mode.png") (Join-Path $b "shot-$mode.png") --out (Join-Path $b "diff-vs-A-$mode.png")
        "$other $mode vs A: $res" | Tee-Object -Append (Join-Path $Out "diffs-$stamp.txt")
    }
}
python $py summary $Out | Tee-Object (Join-Path $Out "summary-$stamp.md")
