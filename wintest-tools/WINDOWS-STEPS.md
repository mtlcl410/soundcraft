# Windows steps: #1963 diag (WASAPI Exclusive on the UFX: silent output when the period is below the RME buffer)

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `31b0de15b55e72c7175d513eaf4b6a6dd1fa526f` | `wintest/1963-diag` | #1963 head `7beb8952` + 1 TEST ONLY commit (`SC_WASAPI_DIAG=1`) |
| Steps head | the tip of this branch | `wintest/1963-diag-steps` | the code head + this file only |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**The defect (12-02 06:38, rme-prs item 5):** RME UFX, RME driver buffer 256. WASAPI Exclusive asked 64 opens at 144 (the device's
minimum period; log `runs at 144 frames, not the 64 chosen`), no xruns, capture runs, but **nothing reaches the output**. With the
RME buffer at 64 the same 144 works; asking 256 works at either RME setting.

**What this head adds:** with `SC_WASAPI_DIAG=1`, every exclusive render and capture stream (the app's and the probes', same code in
`soundcraft-wasapi-host`) prints, per pass, for the first 2 s and then once a second (plus every wait that timed out):
```
wasapi diag render: pass=N t=+X ms wait=ok|TIMEOUT timeouts=K padding=P frames=W pos=RAW (F fr) posqpc=+Y ms skipped=S | d_frames=… d_pos=… dt=…
```
`frames` = frames written (render) / read (capture) so far; `pos` = `IAudioClock::GetPosition` (raw, then as frames at the rate);
`padding` = `GetCurrentPadding`; `d_pos` vs `d_frames` = how far the device moved against what was written since the line before.
A header line per stream (`wasapi diag render: … IAudioClock ok (N Hz) …`) and an `end (… records, … dropped)` line close it.
The lines go to stderr **and** the app log (INFO).

**The question:** in the failing case (RME 256, ask 64 → 144), does the render `pos` stand still (or advance far slower than
`frames`), does `padding` stay at the buffer, do waits time out, or does everything look normal? The control (RME 64, ask 64)
and ask 256 show what normal looks like.

**PC and cabling** (as on 12-02): Windows 11; RME UFX on the **rear** Intel USB port; the UFX loop **Main → Out 2 → In 5** as cabled for
rme-prs (look only). Change no Windows sound setting, endpoint format or TotalMix setting. **Only the RME buffer changes, by hand (§3).**
Close every SoundCraft and anything else that may hold the UFX (an exclusive open then fails with `AUDCLNT_E_DEVICE_IN_USE`).

**Results** go to `E:\soundcraft2026\results\1963-diag\`.

## 1. Build and checks (Developer PowerShell)
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
git -C C:\soundcraft fetch fork wintest/1963-diag-steps
git -C C:\soundcraft worktree add --detach C:\sc\1963-diag fork/wintest/1963-diag-steps
cd C:\sc\1963-diag
git log -1 --format=%H                 # record it
git merge-base --is-ancestor 31b0de15b55e72c7175d513eaf4b6a6dd1fa526f HEAD; $LASTEXITCODE   # expect 0
git diff --stat 31b0de15b55e72c7175d513eaf4b6a6dd1fa526f HEAD   # expect only wintest-tools/WINDOWS-STEPS.md
$env:CARGO_TARGET_DIR="C:\sc\1963-diag-target"
cargo build --release -p soundcraft-wasapi-host --example wasapi_latency --example wasapi_probe
cargo build --release -p soundcraft
cargo test -p soundcraft-wasapi-host
cargo clippy -p soundcraft-wasapi-host -p soundcraft-playback --all-targets -- -D warnings
```
- Mac: `soundcraft-wasapi-host` 27 + 5 tests (3 new in `diag`), msvc clippy clean, `cargo xtask ci` 7/7.
- Any build, clippy or test failure: **stop** and send the full output.

```
$R="E:\soundcraft2026\results\1963-diag"; New-Item -ItemType Directory -Force $R | Out-Null
$L="C:\sc\1963-diag-target\release\examples\wasapi_latency.exe"; $P="C:\sc\1963-diag-target\release\examples\wasapi_probe.exe"
$env:SC_WASAPI_DIAG="1"
& $P --device "UFX" --no-capture > "$R\P0-probe-formats.txt" 2>&1
```
`P0` gives the endpoint names, the device periods and the formats; if `--device "UFX"` matches nothing, use the name it lists
(`喇叭 (RME Fireface UFX)` / the capture's) with `--render` / `--capture`.

## 2. Runs (each 10 s, one at a time, fresh process)
Each run: capture opens first, then render; 20 clicks would need 11 s, so `--clicks 16` fits in 10 s; In 5 is measured.
```
function Run($name, $buf) { & $L --device "UFX" --mode exclusive --buffer $buf --in-channel 5 --clicks 16 --seconds 10 > "$R\$name.txt" 2>&1 }
```

## 3. Order (hands-on: the RME buffer is the person's to change)
| # | RME buffer (Fireface USB Settings › Buffer Size) | Command | Expected |
|---|---|---|---|
| A | **256** (hands-on: check it says 256) | `Run "A-rme256-ask64" 64` | **the failing case**: `runs at 144`, In 5 no click |
| B | 256 | `Run "B-rme256-ask256" 256` | clicks found (16/16) |
| C | **64** (hands-on: set it to 64, wait 5 s) | `Run "C-rme64-ask64" 64` | the good control: `runs at 144`, clicks found |
| — | **back to 256** (hands-on) | — | the PC's normal setting |

If A finds clicks (the defect did not reproduce), run A once more and say so; do not change anything else.

**Optional, same diag in the app (only if the rme-prs item-5 harness is still at hand):** repeat item 5 (WASAPI, Exclusive,
buffer 64, RME 256) with `$env:SC_WASAPI_DIAG="1"` set in the PowerShell that launches SoundCraft; the lines land in its `app.log`.
Copy that log as `$R\app-A.log`.

## 4. Report
Copy `E:\soundcraft2026\results\1963-diag\` back as `1963-diag-win\`. In the report, per run (A, B, C):
1. The `render:` and `capture:` lines (buffer, asked, device periods, GetStreamLatency) and the `In 5:` line (clicks found / sent).
2. Both `wasapi diag … : …IAudioClock …` header lines, the **first 15** `wasapi diag render` and `wasapi diag capture` lines, the
   lines at `t≈+500 ms` and `t≈+1000 ms`, every once-a-second line after 2 s, every `TIMEOUT` line, and both `end` lines:
```
Select-String -Path "$R\A-rme256-ask64.txt" -Pattern "wasapi diag" | Select-Object -First 40
Select-String -Path "$R\A-rme256-ask64.txt" -Pattern "TIMEOUT|IAudioClock|: end|glitches|In 5:|render:|capture:"
```
3. Your one-line reading per run: does the render `pos` advance at the rate (`d_pos ≈ d_frames`), stand still, or lag? `padding`?

No GitHub writes. `$env:SC_WASAPI_DIAG` off afterwards (`Remove-Item Env:SC_WASAPI_DIAG`).

## Mac reference
At `31b0de15`: `cargo fmt --check`; `cargo clippy -p soundcraft-wasapi-host -p soundcraft-playback -p soundcraft-engine --all-targets
--target x86_64-pc-windows-msvc -- -D warnings` clean; `cargo xtask ci` 7/7. Nothing here has run on hardware; the diag code
compiles for Windows but only the record/sampler/printer logic is unit-tested on the Mac.
