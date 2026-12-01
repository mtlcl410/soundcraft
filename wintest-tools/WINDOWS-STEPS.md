# Windows steps: asio-auto4 (a device that stops providing audio is kept and reopened; the input at the output's buffer after a rate change; no stale "Cannot record"; a saved device missing at launch is waited for)

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `5b62922c5fc15f7cd0dd072d697fb6a71b0ae626` | `wintest/asio-auto4` | `wintest/asio-auto3` (`da390951`) + 1 commit `5b62922c` |
| Steps head | the tip of this branch | `wintest/asio-auto4-steps` | `wintest/asio-auto3-steps` (`74413013`) + the code head merged + commits that only touch `wintest-tools/` |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**What changed against `asio-auto3` (`da390951`):**
1. **A device that stops providing audio is kept and reopened (U).** A ClockTooSlow or Stalled stop (and a "Gone" while the transport runs) no longer says "use Reconnect". The take is kept; the status says
   > Recording stopped: “ASIO4ALL v2” stopped providing audio at its configured rate. The take is kept up to there. SoundCraft reopens it when it is back.
   - The streams close; the choice is kept; the silent clock runs. While the transport is **stopped**, SoundCraft reopens the device 2 s later, then 4 s, then every 8 s. ASIO4ALL opens even with the Model 12 unplugged, so a reopen counts only when the output calls back for 1 s at ≥ half its rate; otherwise it is closed again.
   - Log: `audio device “…” stopped providing audio: SoundCraft keeps it chosen, …`, then per try `audio device “…” is listed: reopening it`, `… does not run yet after reopen N; trying again in 4s`, and at the end `… runs again after reopen N: K callbacks in 1.0s`. Status then: `Audio device “…” is back. SoundCraft reopened it.`
   - **Unchanged:** a Gone reported while **stopped** (H3, the Model 12 unplugged while stopped under ASIO4ALL) keeps the earlier path (#1775's idle recovery), which already recovered by itself.
2. **RME native at 96 kHz (item 2).** The input opened on the output's ASIO driver now asks for the buffer the output **runs** at (read again from the stream), not the 256 chosen. An input that was to open first and did not is tried once more right after the output. Log: `audio input opened right after the output, at the output's buffer` (only when the first try failed).
3. **Stale "Cannot record: no audio input device" (item 3)** goes when an input opens.
4. **Item 5:** an unplug that a driver reset reports while **recording** (the UFX on RME native) now says `Recording stopped: “ASIO Fireface USB” is disconnected. The take is kept up to there. SoundCraft reopens it when it is back.` (was: straight to `Audio device “…” is disconnected …`). "is back" follows as before.
5. **Item 6b (H5):** at **launch**, a saved device or audio system that is missing is not replaced: no `using the default`, no ASIO4ALL. Status: `Audio device “ASIO Fireface USB” is not connected. SoundCraft opens it when it is back; to use another device, choose it in Setup › Playback Engine.` (Pro Tools p. 107 prompts for another Playback Engine at launch.) It opens by itself once plugged in.

**The ASIO-only code was never compiled on the Mac** (no ASIO SDK). This head changes one ASIO-only line (`Player::open_input`: `shared_input_buffer(self.device_buffer, running)` with `running` from `stream::running_buffer`). A build error there is a real finding: stop and send the full output.

**Never send a Reconnect** as a recovery and never open the ASIO4ALL panel. If something stays dead, that is the result (FAIL): record it with the logs and go on.

**PC and cabling** (as before): Windows 11. TASCAM Model 12 over USB; ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256" for `E:\soundcraft2026\asio-host\soundcraft.exe`; **In 3 is the analog loopback**; In 1 has nothing plugged in. RME UFX on the **rear** Intel USB port, RME native "ASIO Fireface USB", 48 kHz, RME buffer 256; loopback into **In 5**. Change no Windows sound setting, endpoint format, Model 12 mixer, TotalMix or ASIO4ALL setting.

**Results** go to `E:\soundcraft2026\results\asio-auto4\`.

**Environment** (one PowerShell for every step):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_BUF="256"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN, Env:SC_TEST_SILENT_INPUT_RATE, Env:SC_RATE -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\asio-auto4"; $TS="$H\asio-auto4\scenarios"; $R="E:\soundcraft2026\results\asio-auto4"
$EXE="E:\soundcraft2026\asio-host\soundcraft.exe"; $HOSTDIR="E:\soundcraft2026\asio-host"
function M12 { $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; $env:SC_ZERO_IN="In 1" }
function UFX { $env:SC_DEV="ASIO Fireface USB"; $env:SC_IN="In 5"; $env:SC_ZERO_IN="In 1" }
```

## 1. Build, tests, ci (Developer PowerShell)
```
git -C C:\soundcraft fetch fork wintest/asio-auto4-steps
git -C C:\soundcraft worktree add --detach C:\sc\asio-auto4 fork/wintest/asio-auto4-steps
cd C:\sc\asio-auto4
git log -1 --format=%H                 # record it
git merge-base --is-ancestor 5b62922c5fc15f7cd0dd072d697fb6a71b0ae626 HEAD; $LASTEXITCODE   # expect 0
git diff --stat 5b62922c5fc15f7cd0dd072d697fb6a71b0ae626 HEAD   # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\asio-auto4-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
cargo test -p soundcraft-ui-egui --lib -- reset_tests signal_tests device_return_tests an_armed_input_that_goes_silent
$env:CARGO_TARGET_DIR="C:\sc\asio-auto4-target"; cargo xtask ci     # expect 7/7 (fmt, clippy, test, doctest, assets, layers, wasm)
```
- Mac at `5b62922c`: `device_return_tests` 12, `reset_tests` 12, `signal_tests` 6, `an_armed_input_that_goes_silent…` 1; `soundcraft-playback` lib 168, incl. `an_input_on_the_outputs_driver_asks_for_the_size_the_output_got_at_the_new_rate` and `an_input_that_did_not_open_first_is_tried_after_the_output`.
- If any build, clippy, test or ci step fails, **stop** and send the full output.

**Harness:**
```
New-Item -ItemType Directory -Force $T, $TS | Out-Null
Copy-Item C:\sc\asio-auto4\wintest-tools\* $T -Exclude scenarios
Copy-Item C:\sc\asio-auto4\wintest-tools\scenarios\* $TS
```
`scen.py`'s `take()` now takes a `track` (default "cap"); `silgate.py` U records its last take on **"cap1"** (the 12-02 harness bug), and has the new runs **R** and **L**.

## 2. Fixed host path and the ASIO4ALL profile
1. Close every SoundCraft. 2. Copy `C:\sc\asio-auto4-asio-target\release\soundcraft.exe` to `$EXE`. 3. `& "$HOSTDIR\restore.ps1"`, then `& "$HOSTDIR\verify.ps1"`. If verify fails, stop and report.

## 3. Quick gate, Model 12 (unattended)
```
M12
foreach ($r in 1,2,3) { & $py $H\audio_lock.py $py $T\asio_gate.py $EXE "$R\quick-r$r" s0 s2 }
Select-String -Path "$R\quick-r*\app.log" -Pattern "audio input silent|delivers only silence|audio output trouble|audio input trouble|is disconnected|is not connected|stopped providing audio|does not run yet"
```
- Same pass rules as asio-auto3. Expect **no** grep match.

## 4. Item 2 + 3: rates on RME native (unattended, UFX plugged in)
```
UFX; & $py $TS\silgate.py $EXE "$R\ufx-R" R
```
| Check | Pass |
|---|---|
| `R48000`, `R96000`, `R44100`, `R48000b` `/input-live` | input live within 3 s at **every** rate, 96 kHz included |
| `R…/status-truthful`, `R…/no-cannot-record` | no "Cannot record" / "No audio input" / "unavailable" at 2 s and 5 s, at every rate, **especially R48000b** (item 3) |
| `R…-take/record-first-press`, `/take` | Record on the first press, all pulses (take rate = the device rate) |
| `R96000/device` (INFO) | buffer running 512 |
- Grep `$R\ufx-R\app.log` for `input parameter invalid`, `audio input not opened`, `opened right after the output`, `runs at`; report every line.

## 5. Hands-on (a person at the PC)

### 5a. U: Model 12, ASIO4ALL, unplug while recording (item 1)
```
M12; & $py $TS\silgate.py $EXE "$R\m12-U" U
```
Press Enter; **unplug the Model 12's USB about 5 s into the 30 s take**; when asked, plug it back in and press Enter at once. **Do not press Reconnect.**
| Check | Pass |
|---|---|
| `U/stop-said` | `Recording stopped: “ASIO4ALL v2” stopped providing audio at its configured rate. The take is kept up to there. SoundCraft reopens it when it is back.` (no "Reconnect") |
| `U/take-kept` | the take file exists |
| `U/back` | `Audio device “ASIO4ALL v2” is back. SoundCraft reopened it.` within 40 s of the replug (tries at 2/4/8/8… s + a 1 s check) |
| `U-take/record-first-press`, `/take` | Record on the first press on **cap1**, all pulses |
- Report the log lines `stopped providing audio`, `is listed: reopening it`, `does not run yet`, `runs again`, `audio devices opened`, and any hang (the app not answering for > 2 s while the Model 12 is out: each try opens ASIO4ALL on the UI thread).

### 5b. Optional: UFX on RME native, unplug while recording (item 5)
```
UFX; & $py $TS\silgate.py $EXE "$R\ufx-U" U
```
- `U/stop-said` now expects `Recording stopped: “ASIO Fireface USB” is disconnected. The take is kept up to there. SoundCraft reopens it when it is back.` (the check accepts either cause); then "is back" and a take on cap1.

### 5c. L: UFX unplugged before launch (item 6b)
```
UFX; & $py $TS\silgate.py $EXE "$R\ufx-L" L
```
Unplug the UFX **before** pressing Enter (the harness then launches SoundCraft with "ASIO Fireface USB" saved); plug it in when asked.
| Check | Pass |
|---|---|
| `L/said` | `Audio device “ASIO Fireface USB” is not connected. SoundCraft opens it when it is back; to use another device, choose it in Setup › Playback Engine.` |
| `L/no-other-device` | no `using the default`, no `audio devices opened` naming ASIO4ALL |
| `L/back` | "is back" within 30 s of the plug |
| `L-take` | Record on the first press, all pulses |

## 6. Restore and report
1. Close every SoundCraft; `restore.ps1`, `verify.ps1`; record the result.
2. Report: the steps SHA; build/clippy/test/ci results; the quick gate table and grep; each run's `[PASS]/[FAIL]/[INFO]` lines; every `stopped providing audio`, `is listed`, `does not run yet`, `runs again`, `is not connected`, `is disconnected`, `is back`, `using the default`, `input parameter invalid`, `opened right after the output`, `ERROR`, `panicked` line in full.

Copy `E:\soundcraft2026\results\asio-auto4\` back as `asio-auto4-win\`. No GitHub writes.

## Mac reference
At `5b62922c`: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo clippy -p soundcraft-playback --all-targets --target x86_64-pc-windows-msvc -D warnings` clean; `cargo xtask ci` 7/7 with `CARGO_TARGET_DIR=~/sc-asio-auto4-target` (log: `~/sc-results4/asio-auto4/ci.log`). Unit and app-level tests only; nothing here has run on hardware. `silgate.py` R/L/U changes were only syntax-checked.
