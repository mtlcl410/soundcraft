# Windows steps PRA2: PR-A (#1737 + #1775 integration) with #1737's rate fix

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `8c94333228e0f8ca5e312a109af89fcf4eedcdbe` | `asio/integration-1737-1775` | PR-A `8d05262e` (the head of the `pra` run) merged with #1737's new head `566e67ef` (`caa2af76` rate fix + `566e67ef` comments only). No other change. |
| Steps head | the tip of this branch | `wintest/pra2-steps` | the code head + one commit that only adds `wintest-tools/` |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**What the merge brings to PR-A** (all from #1737 `caa2af76`):
1. On ASIO, before the input opens first, a device listed at another rate than the one about to open has its driver set to that rate (an output of up to two channels at the driver's default buffer, built and dropped at once, never started), and both devices are listed again. Log line: `audio driver set from 48000 Hz to 96000 Hz before the input opens` (or `audio driver: setting … Hz before the input opens: <error>`). This runs on every open that goes through the one reopen path: Apply, Reconnect **and #1775's automatic reopen after a device reset**.
2. A stale `Cannot record: no audio input device` goes once an input opens (next to PR-A's stale device-problem clearing).

**The question this run answers** (Mac cannot): does setting the driver's rate with the throwaway output make the driver ask for a reset that PR-A's reopen then counts? Reading cpal 0.18.2 / asio-sys 0.4.0: a reset request reaches only the streams registered at that moment; the throwaway's own error callback discards it, and it unregisters on drop. A request that comes **later** reaches the new input/output and is reopened as `the driver answering that open` (counted against the 3-in-10-s guard). A reopen at the same rate does not set the rate again (no loop by construction). UNPROVEN on hardware: see the grep in 3c.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**Never send a Reconnect** as a recovery and never open the ASIO4ALL panel or the RME settings. If something stays dead, that is the result (FAIL): record it with the logs and go on.

**PC and cabling** (as in `pra`): Windows 11. TASCAM Model 12 over USB (rear port); ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256" for `E:\soundcraft2026\asio-host\soundcraft.exe`; **In 3 is the analog loopback**; In 1 has nothing plugged in. RME UFX on the **rear** Intel USB port, RME native "ASIO Fireface USB", 48 kHz, RME buffer 256; loopback Main → Out 2 → **In 5**. Change no Windows sound setting, endpoint format, Model 12 mixer, TotalMix or ASIO4ALL setting.

**Results** go to `E:\soundcraft2026\results\pra2\`.

**Environment** (one PowerShell for every step):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_BUF="256"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN, Env:SC_TEST_SILENT_INPUT_RATE, Env:SC_RATE -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\pra2"; $TS="$H\pra2\scenarios"; $R="E:\soundcraft2026\results\pra2"
$EXE="E:\soundcraft2026\asio-host\soundcraft.exe"; $HOSTDIR="E:\soundcraft2026\asio-host"
$SMOKE="$env:USERPROFILE\sc-smoke\run_smoke_win.py"
function M12 { $env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; $env:SC_ZERO_IN="In 1" }
function UFX { $env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO Fireface USB"; $env:SC_IN="In 5"; $env:SC_ZERO_IN="In 1" }
```

## 1. Build, tests, clippy, ci (Developer PowerShell)
```
git -C C:\soundcraft fetch fork wintest/pra2-steps
git -C C:\soundcraft worktree add --detach C:\sc\pra2 fork/wintest/pra2-steps
cd C:\sc\pra2
git log -1 --format=%H                 # record it
git merge-base --is-ancestor 8c94333228e0f8ca5e312a109af89fcf4eedcdbe HEAD; $LASTEXITCODE   # expect 0
git diff --stat 8c94333228e0f8ca5e312a109af89fcf4eedcdbe HEAD   # expect only wintest-tools/ files
# ASIO build
$env:CARGO_TARGET_DIR="C:\sc\pra2-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
cargo test -p soundcraft-ui-egui --lib -- reset_tests audio_input_tests
# WASAPI build (no asio feature) and the full ci
$env:CARGO_TARGET_DIR="C:\sc\pra2-target"; cargo build --release -p soundcraft
cargo xtask ci     # expect 7/7 (fmt, clippy, test, doctest, assets, layers, wasm)
```
- The merge touches ASIO-only code (`Player::with_input`'s `set_rate`, `stream::set_driver_rate`) that the Mac compiles but never runs, and the Mac cannot build `--features asio` at all (no MSVC for asio-sys). A build or clippy error there is a real finding: **stop** and send the full output.
- If `cargo xtask ci` fails only in `midi::tests::a_virtual_device_is_found_heard_and_followed_when_it_goes_away`, run that test alone (a known flake while another MIDI sender is active) and record both.
- Any other failure: **stop** and send the full output.

**Harness:** the `pra` harness (`asio_gate.py`, `scenarios\`), plus `silgate.py` R from `fix-1737-rate`, plus the UTF-8 step log. **Then lay your locally patched `pra` tools over it** (the S5 fixed-point Reconnect and the loop-gain-aware echo, kept in `E:\soundcraft2026\results\pra\tools`): they are not in this branch.
```
New-Item -ItemType Directory -Force $T, $TS | Out-Null
Copy-Item C:\sc\pra2\wintest-tools\* $T -Exclude scenarios
Copy-Item C:\sc\pra2\wintest-tools\scenarios\* $TS
# overlay the patched pra tools (same layout); record which files were overlaid
Get-ChildItem E:\soundcraft2026\results\pra\tools -Recurse -File | Select-Object FullName, Length, LastWriteTime
```
Copy each patched file onto its counterpart in `$T` / `$TS` (keep `silgate.py` and `sclib.py` from this branch unless your patched copy is newer for the same fix). Report the list.

## 2. Fixed host path and the ASIO4ALL profile
1. Close every SoundCraft. 2. Copy `C:\sc\pra2-asio-target\release\soundcraft.exe` to `$EXE`. 3. `& "$HOSTDIR\restore.ps1"`, then `& "$HOSTDIR\verify.ps1"`. If verify fails, stop and report.

## 3. RME native + UFX: the rate cycle (unattended, RME buffer 256)
```
UFX; & $py $TS\silgate.py $EXE "$R\ufx-R" R
```
Rates R48000 → R96000 → R44100 → R48000b (Apply at buffer 256), each watched 5 s, then a 6 s take on **In 5**.

| Check | Pass |
|---|---|
| `R…/no-invalid-parameter` | no `input parameter invalid` and no `audio input not opened` at **any** rate; **96 kHz must PASS now** (it failed on `pra` as M1) |
| `R…/input-live` | input live within 3 s at every rate, 96 kHz included |
| `R…/no-cannot-record-2.0s`, `-5.0s`, `/status-truthful` | no "Cannot record" / "No audio input" / "unavailable" at 2 s and 5 s, every rate, **R48000b** included |
| `R…-take/record-first-press`, `/take` | Record on the first press, **12/12 pulses** at every rate |
| `R…/device` (INFO) | expected: 48k and 44.1k running 256, input channels 30; 96k running **512**, input channels **22** (the channel count can read `None`: it comes from `audio.health input`, which may not carry it on this head; INFO only) |

Report per rate every log line with `audio driver set`, `audio device:`, `runs at`, `cannot open`, `input parameter invalid`, `audio input not opened`, **`audio device reset`**, `left to the user` (the harness prints most under `log:`; grep `app.log` for the last two), and the Playback Engine reply's `buffer_range` / `buffer_note` at 96 kHz (expected `512..=512`, `The device runs only at 512 samples.`).

**Afterwards set the UFX back to 48 kHz** (the run ends at 48 kHz; check TotalMix shows 48 kHz).

## 4. ASIO4ALL + Model 12

### 4a. Check 25 (the device claim), then the quick gate ×3
```
M12
& $py $H\audio_lock.py $py $SMOKE $EXE $R\smoke25-m12 --system ASIO --device "ASIO4ALL" --name "pra2 check25" --only 25
foreach ($r in 1,2,3) { & $py $H\audio_lock.py $py $T\asio_gate.py $EXE "$R\quick-r$r" s0 s2 }
```
- Check 25 must PASS; without it no ASIO4ALL result counts. Quick gate: same pass rules as `pra` (no Reconnect anywhere, input live, Record on the first press).
- If check 25 or the quick gate fails: **stop here** and send `$R\` back.

### 4b. S3, S3x (the rate rows) and S0 ×3
```
M12
& "$TS\run_head.ps1" -Exe $EXE -Out "$R\scenarios\m12" -Label "pra2 8c943332" -HostDir $HOSTDIR -Smoke $SMOKE -Py $py -Lock "$H\audio_lock.py" -Only S3,S3x,S0
```
(`run_head.ps1` runs restore + verify and check 25 before and after by itself; S3 runs twice, S3x at 44100 and 48000.)

| Run | Expected on PRA2 |
|---|---|
| S0 ×3 | no intervention; input live within 3 s; Record on the first press; placement as on `pra` |
| S3 rate48000, S3x 48000, S3 base | pulses, no Reconnect, no "left to the user" |
| S3 rate44100, S3x 44100 | the reopen works and the input runs, but the Model 12 delivers exact zeros: `take` FAIL and `silence-said` / `silent-take-said` FAIL are the **expected** FAIL (no silence detection in PR-A; that is PR-B). **Report them apart.** PR-A's own checks there: no "left to the user", no Reconnect, input live, Record on the first press. |

### 4c. Resets after the rate set, reopen counts, the guard
```
$logs = Get-ChildItem $R -Recurse -Filter app.log
Select-String -Path $logs.FullName -Pattern "audio driver set|audio driver: setting|audio device reset|left to the user|It kept asking|ERROR|panicked" | ForEach-Object { "$($_.Path):$($_.LineNumber): $($_.Line)" } | Out-File -Encoding utf8 "$R\resets.txt"
```
For every `audio driver set from …` line, report the lines that follow it in the same log up to the next Apply / launch:
- each `audio device reset: … (on the input|output, N ms after SoundCraft opened the devices[, the driver answering that open]) … (automatic reopen k of at most 3 within 10s)`: give N and k;
- **PASS:** after a rate change, at most the reopens `pra` saw at the same step (ASIO4ALL: one ~95 ms after the open, one after that reopen), k never reaches 3 for one rate change, no `left to the user` / `It kept asking`, no second `audio driver set` within the same rate change (a reopen at the same rate must not set the rate again);
- **FAIL (report in full):** a reset within ~100 ms of `audio driver set` that a reopen answers with another `audio driver set`; k = 3 or a `left to the user` after a single Apply; a reset whose reopen repeats more than twice.

## 5. Smokes

### 5a. ASIO (ASIO4ALL + Model 12, the same `$EXE`)
```
M12
& $py $H\audio_lock.py $py $SMOKE $EXE $R\smoke-asio-m12 --system ASIO --device "ASIO4ALL" --name "pra2 ASIO4ALL"
```
- Full table; list each check that differs from `pra`'s ASIO4ALL table.

### 5b. WASAPI (Model 12 endpoint)
```
& $py $SMOKE C:\sc\pra2-target\release\soundcraft.exe $R\smoke-wasapi --system WASAPI --device "Model 12" --name "pra2 WASAPI"
```
- Full table; list each check that differs from `pra`'s WASAPI table. Nothing of the merge runs on WASAPI except the stale "Cannot record" clearing.
- Look only (Cancel, no change): the Model 12 recording and playback endpoints' Default Format (expected 2 channels, 48000 Hz).

## 6. Restore and report
1. Close every SoundCraft; `restore.ps1`, `verify.ps1`; record the result.
2. Report, headed **PRA2 DONE**:
   - the steps SHA; build / clippy / test (asio) / `cargo xtask ci` results with counts; the list of overlaid patched tools;
   - step 3's `[PASS]/[FAIL]/[INFO]` lines per rate (96 kHz first), the log lines asked for, `buffer_range` / `buffer_note` at 96 kHz;
   - check 25 (4a and before/after from `run_head.ps1`), the quick gate table;
   - `summary.md` of `m12`, with every `[FAIL]` line, the expected 44.1 kHz exact-zero FAILs listed **apart** from the rest;
   - 4c: `resets.txt` and the per-`audio driver set` table (N, k, PASS/FAIL);
   - the ASIO and WASAPI smoke tables and their differences from `pra`;
   - every `Audio output` (in a status after an input reset), `Cannot record`, `input parameter invalid`, `is not available; using the default`, `ERROR`, `panicked` line in full.

Copy `E:\soundcraft2026\results\pra2\` back as `pra2-win\`. No GitHub writes.

## Mac reference
At `8c943332`: `cargo fmt --check`; `cargo clippy --workspace --all-targets -D warnings`; `cargo clippy -p soundcraft-playback --all-targets --target x86_64-pc-windows-msvc -D warnings` (without `--features asio`: asio-sys needs MSVC and does not build on the Mac); `cargo xtask ci` with its own `CARGO_TARGET_DIR`. Unit and app-level tests only; nothing of this merge has run on hardware.
