# Windows steps: PR-A (integration fixes for #1737 + #1775), the head meant to become the PR

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `8d05262e43528480dc8bbd17f0e4267764dcb914` | `asio/integration-1737-1775` | #1737 (`ca10fadd`) merged with #1775 (`a387ced2`) as on the `asio-auto` line (`6307d503`'s resolution, redone on the current heads), + `6be5ba1a` (= `4768f12d`, zh-Hans for #1775's strings) + `8d05262e` (= `eef9df17`: up to 3 automatic reopens within 10 s, own-open log tag, stale device-problem status cleared, "Audio input:" wording, Record waits for a pending reopen) |
| Steps head | the tip of this branch | `wintest/pra-steps` | the code head + one commit that only adds `wintest-tools/` |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**The code is `asio-auto` `2c73e7cd` without its TEST ONLY commit `02e2f4e2`.** The only source difference from `2c73e7cd`: the INFO line `audio devices opened: output … input …` is gone (it was TEST ONLY). The reset lines stay, in `eef9df17`'s form: `audio device reset: … (on the input|output, N ms after SoundCraft opened the devices[, the driver answering that open]); reopening the devices on the next frame (automatic reopen k of at most 3 within 10s)` and the WARN `… left to the user …`.

**What this head does NOT have** (they are later PRs): no silence detection (no `input.signal` in `audio.health`, no "delivers only silence" status, no rate fallback), no log line on output/input trouble, no keep-the-chosen-device / return-when-back, no stop-and-watch. So on the Model 12 at 44.1 kHz the take is silent **with no message** (as on `2c73e7cd`). The harness's silence checks (`silence-said`, `silent-take-said`) are therefore **expected to FAIL in S3/S3x 44100 on the Model 12**: report them, but they are not PR-A's verdict.

**TEST ONLY steps.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**Never send a Reconnect** as a recovery (S5's clicks are the scenario) and never open the ASIO4ALL panel. If something stays dead, that is the result (FAIL): record it with the logs and go on.

**PC and cabling** (as before): Windows 11. TASCAM Model 12 over USB (rear port); ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256" for `E:\soundcraft2026\asio-host\soundcraft.exe`; **In 3 is the analog loopback**; In 1 has nothing plugged in. RME UFX on the **rear** Intel USB port, RME native "ASIO Fireface USB", 48 kHz, RME buffer 256; loopback into **In 5**. Change no Windows sound setting, endpoint format, Model 12 mixer, TotalMix or ASIO4ALL setting.

**Results** go to `E:\soundcraft2026\results\pra\`.

**Environment** (one PowerShell for every step):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_BUF="256"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN, Env:SC_TEST_SILENT_INPUT_RATE, Env:SC_RATE -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\pra"; $TS="$H\pra\scenarios"; $R="E:\soundcraft2026\results\pra"
$EXE="E:\soundcraft2026\asio-host\soundcraft.exe"; $HOSTDIR="E:\soundcraft2026\asio-host"
$SMOKE="$env:USERPROFILE\sc-smoke\run_smoke_win.py"
function M12 { $env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; $env:SC_ZERO_IN="In 1" }
function UFX { $env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO Fireface USB"; $env:SC_IN="In 5"; $env:SC_ZERO_IN="In 1" }
```

## 1. Build, tests, ci (Developer PowerShell)
```
git -C C:\soundcraft fetch fork wintest/pra-steps
git -C C:\soundcraft worktree add --detach C:\sc\pra fork/wintest/pra-steps
cd C:\sc\pra
git log -1 --format=%H                 # record it
git merge-base --is-ancestor 8d05262e43528480dc8bbd17f0e4267764dcb914 HEAD; $LASTEXITCODE   # expect 0
git diff --stat 8d05262e43528480dc8bbd17f0e4267764dcb914 HEAD   # expect only wintest-tools/ files
# ASIO build
$env:CARGO_TARGET_DIR="C:\sc\pra-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
cargo test -p soundcraft-ui-egui --lib -- reset_tests
# WASAPI build (no asio feature) and the full ci
$env:CARGO_TARGET_DIR="C:\sc\pra-target"; cargo build --release -p soundcraft
cargo xtask ci     # expect 7/7 (fmt, clippy, test, doctest, assets, layers, wasm)
```
- Mac at `8d05262e`: see "Mac reference" below. The ASIO-only code was never compiled on the Mac (no ASIO SDK); a build error there is a real finding: stop and send the full output.
- If any build, clippy, test or ci step fails, **stop** and send the full output.

**Harness** (the scenario harness of `wintest/asio-scenarios-steps`, as last used on `asio-auto4-steps`: `scen.py` with `take(track=…)`; the quick gate of `asio-auto`):
```
New-Item -ItemType Directory -Force $T, $TS | Out-Null
Copy-Item C:\sc\pra\wintest-tools\* $T -Exclude scenarios
Copy-Item C:\sc\pra\wintest-tools\scenarios\* $TS
```

## 2. WASAPI (Model 12 endpoint, unchanged)

The WASAPI build, no host-path copy, no check 25:
```
& $py $SMOKE C:\sc\pra-target\release\soundcraft.exe $R\smoke-wasapi --system WASAPI --device "Model 12" --name "pra WASAPI"
```
- Record the full table. Compare with the last WASAPI table of #1737 alone (`1737-ringfix` run) and list every check that differs.
- Copy every `audio device reset`, `left to the user`, `monitor input was` (WARN), `ERROR`, `panicked` line from the app logs.
- Look only (Cancel, no change): the Model 12 recording and playback endpoints' Default Format; record it (expected 2 channels, 48000 Hz, as left).

## 3. ASIO4ALL + Model 12

### 3a. Host path and profile
1. Close every SoundCraft. 2. Copy `C:\sc\pra-asio-target\release\soundcraft.exe` to `$EXE`. 3. `& "$HOSTDIR\restore.ps1"`, then `& "$HOSTDIR\verify.ps1"`. If verify fails, stop and report.

### 3b. Check 25 (the device claim), then the quick gate
```
M12
& $py $H\audio_lock.py $py $SMOKE $EXE $R\smoke25-m12 --system ASIO --device "ASIO4ALL" --name "pra check25" --only 25
foreach ($r in 1,2,3) { & $py $H\audio_lock.py $py $T\asio_gate.py $EXE "$R\quick-r$r" s0 s2 }
Select-String -Path "$R\quick-r*\app.log" -Pattern "audio device reset|left to the user|ERROR|panicked"
```
- Check 25 must PASS (the Model 12 is the device ASIO4ALL drives); without it no ASIO4ALL result counts.
- Quick gate: same pass rules as `asio-auto` (no Reconnect anywhere, input live, Record on the first press).
- If check 25 or the quick gate fails: **stop here** and send `$R\` back.

### 3c. The ASIO4ALL + #1737 full smoke (the same exe)
```
& $py $H\audio_lock.py $py $SMOKE $EXE $R\smoke-asio-m12 --system ASIO --device "ASIO4ALL" --name "pra ASIO4ALL"
```
- Record the full table; list each check that differs from `asio-auto` `2c73e7cd`'s ASIO4ALL table if you have it.

### 3d. Scenario table S0–S7 (unattended, about 30 min), then S6 (about 32 min)
```
M12
& "$TS\run_head.ps1" -Exe $EXE -Out "$R\scenarios\m12" -Label "pra 8d05262e" -HostDir $HOSTDIR -Smoke $SMOKE -Py $py -Lock "$H\audio_lock.py" -Only S0,S1,S2,S3,S3x,S4,S5,S7 -S1Launches 1
& "$TS\run_head.ps1" -Exe $EXE -Out "$R\scenarios\m12-s6" -Label "pra 8d05262e" -HostDir $HOSTDIR -Smoke $SMOKE -Py $py -Lock "$H\audio_lock.py" -Only S6
```
`run_head.ps1` runs restore + verify and check 25 before and after by itself.

| Run | Expected on PR-A |
|---|---|
| S0 ×3, S1 (64–1024), S2, S4, S7 | no intervention; input live within 3 s; Record on the first press; placement spread ≤ 2 (as `asio-auto2` `196d00be`: K = 642) |
| any event with an ASIO4ALL reset (~95 ms after an open, on the input) | `audio device reset: … (on the input, … ms after SoundCraft opened the devices, the driver answering that open); reopening the devices on the next frame (automatic reopen 1 of at most 3 within 10s)`; status at 2 s says "Audio input: …", never "Audio output", never "Reconnect" |
| S3 base, S3 rate48000, S3x 48000 | pulses, no Reconnect |
| S3 rate44100, S3x 44100 | the auto-reopen works and the input runs, but the Model 12 delivers exact zeros: `take` FAIL and `silence-said` / `silent-take-said` FAIL are **expected** here (no silence detection in PR-A; it is PR-B). PR-A's own checks there: no "left to the user", no Reconnect, input live, Record on the first press. |
| S5 | the two Reconnect clicks (the scenario); live after each, takes PASS |
| S6 | 1200/1200-style minute takes, spread 0; the 10 min take placed and complete |

## 4. RME native + UFX (rear port, In 5)

Close every SoundCraft. The same `$EXE` (it is the ASIO build). The UFX must be the only device used: `UFX` sets it.

### 4a. Smoke
```
UFX
& $py $SMOKE $EXE $R\smoke-asio-ufx --system ASIO --device "ASIO Fireface USB" --name "pra RME native"
```
- **M1 note (known, being fixed in #1737 separately):** after a rate change to **96 kHz**, #1737's input-first open uses the device information read at the old rate; on RME native the input can be refused (`input parameter invalid`) and the output re-inits at 512. If a 96 kHz check fails this way, record it as "M1 (#1737 input-first at 96 kHz)", copy the log lines, and **go on**: it does not block this run. Back at 48 kHz the input must work; if the status line still says "Cannot record: no audio input device" while it records, record that too (that stale status is a question for PR-A vs a later PR).

### 4b. Scenario table S0–S7 on RME native
`run_head.ps1` restores the ASIO4ALL profile and runs check 25 on ASIO4ALL; for the UFX run `scen.py` directly:
```
UFX
$O="$R\scenarios\ufx"; New-Item -ItemType Directory -Force $O | Out-Null
function U($run, [string[]]$a) { & $py $H\audio_lock.py $py "$TS\scen.py" $EXE "$O\$run" @a *>&1 | Out-File "$O\$run.console.txt"; Select-String -Path "$O\$run\log.txt" -Pattern '^VERDICT' | Select-Object -Last 1; Start-Sleep 3 }
foreach ($r in 1,2,3) { U "S0-r$r" @("S0") }
foreach ($b in 64,128,256,512,1024) { U "S1-b$b-r1" @("S1","$b") }
U "S2" @("S2"); U "S3-r1" @("S3"); U "S3-r2" @("S3"); U "S3x-44100" @("S3x","44100"); U "S3x-48000" @("S3x","48000")
U "S4" @("S4"); U "S5" @("S5"); U "S7" @("S7","120")
& $py "$TS\summarize.py" "$R\scenarios" ufx | Out-File -Encoding utf8 "$O\summary.md"
```
- Expected (as on NIGHT2's RME table): no intervention anywhere; S1 placement 0 at 64–1024; no open-time reset. RME native delivers a signal at 44.1 kHz, so S3/S3x 44100 should record pulses (no silence FAIL expected here).
- S6 on the UFX is optional (`U "S6" @("S6","20","10")`, about 32 min): run it only if time allows.

## 5. Restore and report
1. Close every SoundCraft; `restore.ps1`, `verify.ps1`; record the result.
2. Look only (Cancel, no change): the Model 12 endpoints must still be 2 channels, 48000 Hz.
3. Report:
   - the steps SHA; build / clippy / test (asio) / `cargo xtask ci` results;
   - the WASAPI smoke table and its differences from #1737 alone;
   - check 25 (3b, and before/after from `run_head.ps1`), the quick gate table, the ASIO4ALL smoke table;
   - `summary.md` of `m12`, `m12-s6` and `ufx`, with every `[FAIL]` line and whether it is one of the expected S3/S3x-44100 silence FAILs on the Model 12;
   - the RME smoke table and the M1 result at 96 kHz;
   - every `audio device reset`, `left to the user`, `It kept asking`, `Audio output` (in a status after an input reset), `Cannot record`, `input parameter invalid`, `is not available; using the default`, `ERROR`, `panicked` line in full.

Copy `E:\soundcraft2026\results\pra\` back as `pra-win\`. No GitHub writes.

## Mac reference
At `8d05262e`: `cargo fmt --check`; `cargo clippy --workspace --all-targets -D warnings`; `cargo clippy -p soundcraft-playback --all-targets --target x86_64-pc-windows-msvc -D warnings`; `cargo xtask ci` with its own `CARGO_TARGET_DIR`. Unit and app-level tests only: no Core Audio hardware smoke at this head yet (the UFX is on the Windows PC). The same code (plus one TEST ONLY log line) at `2c73e7cd` passed the Mac UFX smoke 1–9 and 11 (10, 12 SKIP).
