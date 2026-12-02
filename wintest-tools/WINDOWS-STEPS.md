# Windows steps: fix-1737-rate (#1737: the input opens first at a new rate with what the ASIO driver offers there)

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `caa2af76b57229b5b01f5ca7ccfbf636cf6a1fbd` | `fix-1737-rate` | #1737 head `ca10fadd` (fork `work/g01-monitor`) + 1 commit `caa2af76` |
| Steps head | the tip of this branch | `wintest/fix-1737-rate-steps` | the code head + one commit that only adds `wintest-tools\` (this file and the harness) |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**The defect (Windows 12-02, RME UFX, native "ASIO Fireface USB", RME buffer 256).** `cpal-probe --list` after the rate was set: 48 kHz 30 in / 30 out, buffer 256..=256; 96 kHz **22 in / 22 out, 512..=512**. #1737 alone, rate cycle at 96 kHz: `audio input not opened with the output: input parameter invalid`, then the output ran at 512 (buffer default) and no input opened. Cause: the input-first open used the device as listed at the OLD rate (30 inputs, 256..=256).

**What changed against `ca10fadd`:**
1. On ASIO, before the input opens first, a device listed at another rate than the one about to open has its driver set to that rate (a stereo output at the driver's default buffer, built and dropped at once, never started), and both devices are listed again. Then the input opens first, and the output, with the channels and the buffer range the driver offers at that rate. New log line: `audio driver set from 48000 Hz to 96000 Hz before the input opens` (or `audio driver: setting … Hz before the input opens: <error>`).
2. A buffer outside the current range opens at the driver's default, with the existing note (`The device runs only at 512 samples.`); the reported `buffer_range` is the current one.
3. A stale `Cannot record: no audio input device` goes once an input opens.

**Code that runs only on ASIO** (it compiles on the Mac, but never runs there): `crates/playback/src/lib.rs` `Player::with_input`, the `set_rate` closure (`host.id().name() == "ASIO" && stream::set_driver_rate(d, &rates)`), and `crates/playback/src/stream.rs` `set_driver_rate` (about 25 lines). A build or runtime error there is a real finding: stop and send the full output.

**Never send a Reconnect** as a recovery and never open the ASIO4ALL panel or the RME settings. If something stays dead, that is the result (FAIL): record it with the logs and go on.

**PC and cabling** (as before): Windows 11. TASCAM Model 12 over USB; ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256" for `E:\soundcraft2026\asio-host\soundcraft.exe`; **In 3 is the analog loopback**; In 1 has nothing plugged in. RME UFX on the **rear** Intel USB port, RME native "ASIO Fireface USB", 48 kHz, RME buffer 256; loopback Main → **Out 2 → In 5**. Change no Windows sound setting, endpoint format, Model 12 mixer, TotalMix or ASIO4ALL setting.

**Results** go to `E:\soundcraft2026\results\fix-1737-rate\`.

**Environment** (one PowerShell for every step):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_BUF="256"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN, Env:SC_TEST_SILENT_INPUT_RATE, Env:SC_RATE -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\fix-1737-rate"; $TS="$H\fix-1737-rate\scenarios"; $R="E:\soundcraft2026\results\fix-1737-rate"
$EXE="E:\soundcraft2026\asio-host\soundcraft.exe"; $HOSTDIR="E:\soundcraft2026\asio-host"
function M12 { $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; $env:SC_ZERO_IN="In 1" }
function UFX { $env:SC_DEV="ASIO Fireface USB"; $env:SC_IN="In 5"; $env:SC_ZERO_IN="In 1" }
```

## 1. Build, tests, clippy, ci (Developer PowerShell)
```
git -C C:\soundcraft fetch fork wintest/fix-1737-rate-steps
git -C C:\soundcraft worktree add --detach C:\sc\fix-1737-rate fork/wintest/fix-1737-rate-steps
cd C:\sc\fix-1737-rate
git log -1 --format=%H                 # record it
git merge-base --is-ancestor caa2af76b57229b5b01f5ca7ccfbf636cf6a1fbd HEAD; $LASTEXITCODE   # expect 0
git diff --stat caa2af76b57229b5b01f5ca7ccfbf636cf6a1fbd HEAD   # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\fix-1737-rate-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
cargo test -p soundcraft-ui-egui --lib -- audio_input_tests
$env:CARGO_TARGET_DIR="C:\sc\fix-1737-rate-target"; cargo build --release -p soundcraft
cargo xtask ci     # expect 7/7 (fmt, clippy, test, doctest, assets, layers, wasm)
```
- Mac at `caa2af76`: `soundcraft-playback` lib 150, incl. `after_a_rate_change_both_streams_open_with_what_the_driver_offers_at_the_new_rate` and `the_devices_are_listed_again_only_after_the_rate_was_set`; `audio_input_tests` 2, incl. `an_input_that_opens_clears_the_cannot_record_it_caused`.
- If `cargo xtask ci` fails only in `midi::tests::a_virtual_device_is_found_heard_and_followed_when_it_goes_away`, run that test alone (a known flake while another MIDI sender is active) and record both.
- If any other build, clippy, test or ci step fails, **stop** and send the full output.

**Harness:**
```
New-Item -ItemType Directory -Force $T, $TS | Out-Null
Copy-Item C:\sc\fix-1737-rate\wintest-tools\* $T -Exclude scenarios
Copy-Item C:\sc\fix-1737-rate\wintest-tools\scenarios\* $TS
```
(The asio-auto4 harness; `silgate.py` R now also checks the status at 5 s, `input parameter invalid` in the log per rate, and the input channel count.)

## 2. Fixed host path and the ASIO4ALL profile
1. Close every SoundCraft. 2. Copy `C:\sc\fix-1737-rate-asio-target\release\soundcraft.exe` to `$EXE`. 3. `& "$HOSTDIR\restore.ps1"`, then `& "$HOSTDIR\verify.ps1"`. If verify fails, stop and report.

## 3. THE FIX: rates on RME native (unattended, UFX plugged in, RME buffer 256)
```
UFX; & $py $TS\silgate.py $EXE "$R\ufx-R" R
```
Rates 48 → 96 → 44.1 → 48 kHz (Apply at buffer 256), each watched 5 s, then a 6 s take on **In 5** (pulses on their own track to Main → Out 2 → In 5).

| Check | Pass |
|---|---|
| `R…/no-invalid-parameter` | no `input parameter invalid` and no `audio input not opened` at **any** rate (96 kHz above all) |
| `R…/input-live` | input live within 3 s at every rate |
| `R…/no-cannot-record-2.0s`, `-5.0s`, `/status-truthful` | no "Cannot record" / "No audio input" / "unavailable" at 2 s and 5 s, every rate, **R48000b** included |
| `R…-take/record-first-press`, `/take` | Record on the first press, all pulses (take rate = device rate) |
| `R…/device` (INFO) | expected: 48k and 44.1k buffer 256 running 256, input channels 30; 96k buffer default running **512**, input channels **22** |

Report every log line with `audio driver set`, `audio device:`, `runs at`, `audio devices opened`, `cannot open`, `input parameter invalid`, `audio input not opened` per rate (the harness prints them under `log:`), and the Playback Engine reply's `buffer_range` and `buffer_note` at 96 kHz (expected `512..=512`, `The device runs only at 512 samples.`).

**Afterwards set the UFX back to 48 kHz** (the run ends at 48 kHz; check TotalMix shows 48 kHz).

## 4. Quick gate, Model 12 on ASIO4ALL (unattended; no regression)
```
M12
foreach ($r in 1,2,3) { & $py $H\audio_lock.py $py $T\asio_gate.py $EXE "$R\quick-r$r" s0 s2 }
Select-String -Path "$R\quick-r*\app.log" -Pattern "audio input silent|delivers only silence|audio output trouble|audio input trouble|input parameter invalid|audio input not opened|audio driver set"
```
- Same pass rules as #1737 / asio-auto3. Expect **no** grep match except, at most, `audio driver set` when ASIO4ALL was listed at another rate than 48 kHz (report it; it is not a failure).

## 5. WASAPI smoke (Model 12)
```
& $py $env:USERPROFILE\sc-smoke\run_smoke_win.py C:\sc\fix-1737-rate-target\release\soundcraft.exe $R\smoke-wasapi --system WASAPI --device "Model 12" --name "fix-1737-rate WASAPI"
```
- Record the full PASS/FAIL table and compare it with #1737's last WASAPI table; list every check that differs. Nothing in this commit runs on WASAPI except the stale-status clearing.

## 6. Restore and report
1. Close every SoundCraft; `restore.ps1`, `verify.ps1`; record the result.
2. Report: the steps SHA; build/clippy/test/ci results with counts; step 3's `[PASS]/[FAIL]/[INFO]` lines and the log lines asked for; the quick gate table and grep; the WASAPI table; every `ERROR` or `panicked` line in full.

Copy `E:\soundcraft2026\results\fix-1737-rate\` back as `fix-1737-rate-win\`. No GitHub writes.

## Mac reference
At `caa2af76`: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo clippy -p soundcraft-playback --all-targets --target x86_64-pc-windows-msvc -D warnings` clean; `cargo xtask ci` 7/7 with `CARGO_TARGET_DIR=~/sc-1737-rate-target` (log: `~/sc-results4/1737-rate/ci.log`). Unit tests only (a fake driver whose channels and buffer depend on the rate); nothing here has run on hardware. The `silgate.py` R changes were only syntax-checked.
