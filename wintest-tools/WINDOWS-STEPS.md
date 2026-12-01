# Windows steps: asio-auto3 (a recorded input of exact zeros is said mid-take; device trouble is logged; a chosen device that goes away is kept and reopened)

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `da39095164ca8b840e0e827fd1be28fa3fc48c43` | `wintest/asio-auto3` | `wintest/asio-auto2` (`196d00be`, the no-intervention build) + 3 commits: `34116fb3` (log every device trouble), `2a872eeb` (per-recorded-input silence, health), `da390951` (keep a chosen device that went away, reopen it when back) |
| Steps head | the tip of this branch | `wintest/asio-auto3-steps` | `wintest/asio-auto2-steps` (`ce4f13f1`) + the code head merged + commits that only touch `wintest-tools/` (this file and `scenarios/silgate.py`) |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**What changed against `asio-auto2` (`196d00be`):**
1. **Per recorded input, not sticky.** While recording, the input watches only the device channels the takes record. A recorded input of exact zeros (+0.0 or −0.0) for 1 s or more is said:
   > Audio input “ASIO4ALL v2”: In 3 delivers only silence. Check the cable or the interface.
   - The text goes when its signal returns. Log: `audio input silent: “…” In 3 delivered only exact zeros for 1s or more while recording` (WARN), `audio input signal: “…” In 3 delivers a signal again` (INFO).
   - A channel nothing records (Model 12 In 1, exact zeros by design) is never looked at.
   - Exact zeros only. A muted source over an analog loopback still carries the converter's noise floor: that is **not** said, by design (a quiet mic must not raise an alarm).
   - After the take, an input that recorded only exact zeros from its first frame to its last is named: `Recorded 2 clip(s), but In 1 recorded only silence (every sample exactly zero). Check the cable or the interface.`
   - The device-wide check of `asio-auto2` (every channel exact zero since the open; rate fallback) is unchanged.
2. **Logs.** Every device trouble branch writes one WARN: `audio output trouble: ClockTooSlow on “…” at 48000 Hz while recording: …`, `audio output trouble: “…” is unavailable while …`, `audio input trouble: “…” stopped sending audio while recording; …`, `audio input trouble: writing the take failed …`.
3. **`audio.health` → `input`:** `callbacks`, `frames` (since the input opened, never reset), `channels`, `recorded` (while recording: `[{input: "In 3", silent_ms}]`), `silent_inputs` (the recorded inputs at ≥ 1000 ms).
4. **Item 6: a chosen device missing at an automatic reopen.** After a driver reset, if the chosen system/output/input device is not there, SoundCraft does **not** open the default (ASIO4ALL) in its place. It keeps the choice, runs the silent clock, logs `audio device “…” is disconnected: SoundCraft keeps it chosen, …`, and says:
   > Audio device “ASIO Fireface USB” is disconnected. SoundCraft reopens it when it is back.
   - Every 2 s while stopped, a probe thread looks for it; when it is there: `audio device “…” is back: reopening it` and the status `Audio device “…” is back. SoundCraft reopened it.`
   - Apply/Reconnect (the user's own open) keeps today's fallback and now says `Audio device “X” is not available: SoundCraft opened “Y” instead. …`.
   - The probe looks the device up through cpal, which loads the ASIO drivers listed before the chosen one. That cost is unmeasured: report any ASIO4ALL or driver oddity while the UFX is away.

**Never send a Reconnect** as a recovery and never open the ASIO4ALL panel. If something stays dead, that is the result (FAIL): record it with the logs and go on.

**PC and cabling** (as before):
- Windows 11. TASCAM Model 12 over USB; ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256" for `E:\soundcraft2026\asio-host\soundcraft.exe`. **In 3 is the analog loopback** (SUB OUT L → ch 3). In 1 has nothing plugged in.
- RME UFX on the **rear** Intel USB port (never the front-panel ASMedia hub), RME native ASIO "ASIO Fireface USB", 48 kHz, RME buffer 256; the loopback used in the 12-02 rear-port runs into **In 5**.
- Change no Windows sound setting, endpoint format, Model 12 mixer, TotalMix or ASIO4ALL setting.

**Results** go to `E:\soundcraft2026\results\asio-auto3\`.

**Environment** (one PowerShell for every step):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_BUF="256"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN, Env:SC_TEST_SILENT_INPUT_RATE -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\asio-auto3"; $TS="$H\asio-auto3\scenarios"; $R="E:\soundcraft2026\results\asio-auto3"
$EXE="E:\soundcraft2026\asio-host\soundcraft.exe"; $HOSTDIR="E:\soundcraft2026\asio-host"
function M12 { $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; $env:SC_ZERO_IN="In 1" }
function UFX { $env:SC_DEV="ASIO Fireface USB"; $env:SC_IN="In 5"; $env:SC_ZERO_IN="In 1" }
```

---

## 1. Build and tests (Developer PowerShell)

```
git -C C:\soundcraft fetch fork wintest/asio-auto3-steps
git -C C:\soundcraft worktree add --detach C:\sc\asio-auto3 fork/wintest/asio-auto3-steps
cd C:\sc\asio-auto3
git log -1 --format=%H                 # record it
git merge-base --is-ancestor da39095164ca8b840e0e827fd1be28fa3fc48c43 HEAD; $LASTEXITCODE   # expect 0
git diff --stat da39095164ca8b840e0e827fd1be28fa3fc48c43 HEAD   # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\asio-auto3-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
cargo test -p soundcraft-ui-egui --lib -- reset_tests signal_tests device_return_tests an_armed_input_that_goes_silent
```
- Mac at `da390951`: `signal_tests` 6, `device_return_tests` 4, `an_armed_input_that_goes_silent…` 1, `reset_tests` as on `asio-auto2`; `soundcraft-playback` lib 166 passed.
- **The ASIO code was never compiled on the Mac** (no ASIO SDK). This head adds no ASIO-only code, but `Player::without_device` builds a `Player` whose ASIO fields exist only with `--features asio`: a build error there is a real finding. If any build or clippy fails, **stop** and send the full output.

**Harness:**
```
New-Item -ItemType Directory -Force $T, $TS | Out-Null
Copy-Item C:\sc\asio-auto3\wintest-tools\* $T -Exclude scenarios
Copy-Item C:\sc\asio-auto3\wintest-tools\scenarios\* $TS
```
`$TS\silgate.py` is new (standard library only; it imports `scen.py`, `sclib.py`, `wavio.py` from the same folder).

## 2. Fixed host path and the ASIO4ALL profile

1. Close every SoundCraft.
2. Copy `C:\sc\asio-auto3-asio-target\release\soundcraft.exe` to `$EXE`.
3. Run `& "$HOSTDIR\restore.ps1"`, then `& "$HOSTDIR\verify.ps1"`. If verify fails, stop and report.

## 3. Quick gate (about 10 minutes, unattended)

### 3a. Model 12 on ASIO4ALL: the old gate must not change
```
M12
foreach ($r in 1,2,3) { & $py $H\audio_lock.py $py $T\asio_gate.py $EXE "$R\quick-r$r" s0 s2 }
Select-String -Path "$R\quick-r*\app.log" -Pattern "audio input silent|delivers only silence|audio output trouble|audio input trouble|is disconnected"
```
- Same lines and pass rules as `asio-auto2`. Expect **no** match of the grep (no false alarm; no trouble).

### 3b. Silence gate, Model 12 (In 3 armed, In 1 not)
```
M12
foreach ($g in "G1","G2","G3") { & $py $H\audio_lock.py $py $TS\silgate.py $EXE "$R\m12-$g" $g }
```
| Run | What it does | Pass |
|---|---|---|
| G1 | 8 s take on **In 3 only**, pulses playing. In 1 (exact zeros) is not armed. | No "only silence" on the status line at any 0.1 s poll or after Stop; `audio.health input.recorded` = `[In 3]` only; `silent_inputs` always empty. **This is the check for no false alarm on an unarmed exact-zero channel.** |
| G2 | 6 s take on In 3 **and In 1**. | If In 1's take is exact zeros (expected on the Model 12): "Audio input “ASIO4ALL v2”: In 1 delivers only silence…" within **2 s** of the press, and after Stop "…but In 1 recorded only silence…". In 3 is never named. If In 1 is not exact zeros: INFO (no positive control); report its `zero_fraction`. |
| G3 | 14 s take on In 3; the harness **mutes the pulse track at 4 s** (it stops sending pulses) and unmutes it at 9 s. | Judged from the take file. If In 3 then carried **exact zeros ≥ 1.2 s**: the silence text within **2 s** of the mute, and gone within **2 s** of the unmute. If it carried the **noise floor** (longest exact-zero run < 0.9 s): INFO `G3/floor`, and PASS only if the status **never** said silence (by design: a floor is not silence). |

### 3c. Silence gate, UFX rear port (RME native ASIO, In 5 armed)
```
UFX
foreach ($g in "G1","G2","G3") { & $py $TS\silgate.py $EXE "$R\ufx-$g" $g }
```
- Same table with In 5 for In 3. On the UFX, In 1 (a mic preamp) probably carries a floor, so G2 is likely INFO, and G3 likely `floor` + no false alarm. Both are valid results; report them.
- `audio_lock.py` is for the ASIO4ALL profile; it is not needed for the RME driver.

If any G run FAILs: send `$R\*-G*\` (log.txt, result.json, app.log) back and stop.

## 4. Hands-on (a later session with a person at the PC; not tonight)

### 4a. Unplug while recording, ASIO4ALL + Model 12 (item 4; the 12-01 S8 gap)
```
M12; & $py $TS\silgate.py $EXE "$R\m12-U" U
```
Press Enter when asked; **unplug the Model 12's USB about 5 s into the 30 s take**; replug when asked. Pass: if the take holds ≥ 1.2 s of exact zeros, "In 3 delivers only silence" within 2 s of the zeros (the take file gives when); an `audio input silent` WARN in the log; after the replug the input is live and a take records pulses. Also note any `audio output trouble` / `audio input trouble` WARN (they are new): if ASIO4ALL stops calling back instead of sending zeros, the stall path fires and must now leave a log line.

### 4b. Unplug while stopped, RME native + UFX (item 6)
```
UFX; & $py $TS\silgate.py $EXE "$R\ufx-D" D
```
Unplug the UFX when asked (transport stopped); wait for the next prompt (30 s); plug it back in and press Enter at once. Pass:
- the status says "Audio device “ASIO Fireface USB” is disconnected. SoundCraft reopens it when it is back." (`D/said`);
- no "audio devices opened" line names another device and no "using the default" line appears while it is away (`D/no-other-device`); `ui.audio_device` still names the UFX (`D/choice-kept`, INFO);
- after the replug, "is back" within 30 s (`D/back`; the UFX needs a few seconds to enumerate), and a take records pulses.
- If the RME driver does **not** ask for a reset on unplug (the output is reported gone instead), item 6 does not apply: the old "is unavailable … Reconnect" path runs. Record which happened (the log's `audio device reset` or `audio output trouble: Gone` line).

### 4c. Optional: the same unplug on the UFX under ASIO4ALL
Not needed for the gate. With ASIO4ALL chosen, the driver itself stays present, so item 6 does not apply; only item 4 (zeros said within 2 s) does.

## 5. Restore and report

1. Close every SoundCraft; run `restore.ps1` and `verify.ps1`; record the result.
2. Report:
   - the steps SHA; build, clippy and test results with `--features asio`;
   - the quick gate table (3a) and its grep;
   - for each G run: the `[PASS]/[FAIL]/[INFO]` lines of `log.txt`, the `statuses` and `silent_inputs` of the TAKE row, and each file's `longest_zero_s` / `zero_fraction`;
   - every `audio input silent`, `audio input signal`, `audio output trouble`, `audio input trouble`, `is disconnected`, `is back`, `using the default`, `ERROR` and `panicked` line in full.

Copy `E:\soundcraft2026\results\asio-auto3\` back as `asio-auto3-win\`. No GitHub writes.

## Mac reference (no hardware tonight)

At `da390951`: `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings` and `cargo clippy -p soundcraft-playback --all-targets --target x86_64-pc-windows-msvc -D warnings` clean; `cargo xtask ci` 7/7 (fmt, clippy, test, doctest, assets, layers, wasm) with `CARGO_TARGET_DIR=~/sc-asio-auto3-target`. Unit and app-level tests only:
- `record::tests::an_armed_input_of_exact_zeros_after_a_signal_is_reported_until_it_returns` (simulates the unplug: a signal, then every channel exact zeros; said within 1 s; In 1 never), `a_take_of_only_exact_zeros_names_its_input`, `only_watched_channels_are_scanned_…`;
- `app::playback::tests::an_armed_input_that_goes_silent_is_said_while_recording_and_named_after_the_take`;
- `device_return_tests` (4) and `devices::a_missing_choice_is_the_first_chosen_thing_not_there`.

`silgate.py` was only syntax-checked, and its WAV analysis was tested on a synthetic file: it has **not** driven the app yet.
