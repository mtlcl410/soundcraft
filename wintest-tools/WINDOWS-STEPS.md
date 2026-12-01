# Windows steps: asio-auto2 (ASIO4ALL on the Model 12: an input of digital silence is said, and SoundCraft goes back to a rate that works)

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `196d00bef1a6f13a663fd4ce00a4e5a9cc55c2ad` | `wintest/asio-auto2` | `wintest/asio-auto` (`2c73e7cd`) + the silent-input detection, status, take message and rate fallback (`648de8cd`, `d69caf3f`, `ed57cef1`, `196d00be`) + one TEST ONLY hook commit (`762f6d46`) |
| Steps head | the tip of the branch (the code head merged in, plus commits that only add `wintest-tools/`) | `wintest/asio-auto2-steps` | the code head + one commit that only adds `wintest-tools/` (this file, the quick gate from `wintest/asio-auto-steps` `65ba5ffb`, and the scenario harness from `wintest/asio-scenarios-steps` `50e05c18` with the new silence checks) |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**Since the first Windows run (`ed57cef1`):** `196d00be` clears the "…but the audio is silent…" take message when the devices open again (Apply, Reconnect, automatic reopen), as device problems are cleared. Another status stays. On Windows it was still shown 0.5 s after the Apply to 48 kHz in both S3 runs; on the Mac the Core Audio reopen hid it, and the new unit test `a_silent_take_message_goes_when_the_devices_open_again` fails without the fix. **Rerun S3 ×2 only** (step 4, first command); the quick gate and the rest need no rerun.

**What changed against `asio-auto` (`2c73e7cd`):**
1. **Detection.** The input notes whether any sample on any channel is not exactly zero since its stream opened.
   - 1 s of exact zeros on **every** channel makes the input "silent".
   - `audio.health` → `input.signal` is `waiting`, `heard` or `silent`.
   - Log lines (INFO/WARN):
     - `audio input signal: “…” delivers a signal at N Hz`
     - `audio input silent: “…” delivered only exact zeros on all N channel(s) for 1s after it opened at N Hz`
2. **Status line** while silent (once per open, and again when a recording starts):
   > Audio input: “ASIO4ALL v2” delivers only silence at 44.1 kHz (every input exactly zero). The interface may be running at another rate: set it to 44.1 kHz, or choose 48 kHz in Setup › Playback Engine.
3. **Going back to a rate that works.** If the same input delivered a signal at another rate earlier in this run, and the transport is stopped, SoundCraft sets the device rate back to that rate, reopens, and says:
   > Audio input: “ASIO4ALL v2” delivered only silence at 44.1 kHz (every input exactly zero), so SoundCraft went back to 48 kHz, where it delivered audio. To record at 44.1 kHz, set the interface to 44.1 kHz first, then choose 44.1 kHz again in Setup › Playback Engine.
   - Log line: `audio input silent: going back to 48000 Hz, where “…” last delivered a signal`.
   - ASIO4ALL's reset after that reopen keeps this message.
   - If the user chooses 44.1 kHz again, SoundCraft does not go back again; it only says the silence.
4. **Record** is never refused or stopped. A take recorded from a silent input ends with:
   > Recorded 1 clip(s), but the audio is silent: “ASIO4ALL v2” delivered only exact zeros at 44100 Hz. Check the interface's rate and clock.
5. **TEST ONLY hook** `SC_TEST_SILENT_INPUT_RATE=<Hz>`: an input opened at that rate delivers exact zeros (the Mac's stand-in for the Model 12). **Do not set it on Windows**: the Model 12 does this for real.

**Never send a Reconnect** and never open the ASIO4ALL panel. If something stays dead, that is the result (FAIL): record it with the logs and go on.

**PC and cabling** (as before):
- Windows 11, TASCAM Model 12 over USB.
- ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256", for the fixed host path `E:\soundcraft2026\asio-host\soundcraft.exe`.
- **In 3 is the analog loopback** (SUB OUT L → ch 3).
- Change no Windows sound setting, endpoint format, Model 12 mixer or ASIO4ALL setting. Unplug nothing.
- **Look at the Model 12's front panel during S3** (photo or note): does it show "USB Fs mismatch" while SoundCraft is at 44.1 kHz, and does the message go once SoundCraft goes back to 48 kHz?

**Results** go to `E:\soundcraft2026\results\asio-auto2\`.

**Environment** (one PowerShell for every step):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; $env:SC_BUF="256"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN, Env:SC_TEST_SILENT_INPUT_RATE -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\asio-auto2"; $TS="$H\asio-auto2\scenarios"; $R="E:\soundcraft2026\results\asio-auto2"
$EXE="E:\soundcraft2026\asio-host\soundcraft.exe"; $HOSTDIR="E:\soundcraft2026\asio-host"
```

---

## 1. Build and tests (Developer PowerShell)

```
git -C C:\soundcraft fetch fork wintest/asio-auto2-steps
git -C C:\soundcraft worktree add --detach C:\sc\asio-auto2 fork/wintest/asio-auto2-steps
cd C:\sc\asio-auto2
git log -1 --format=%H                 # record it; the code head must be an ancestor
git diff --stat 196d00bef1a6f13a663fd4ce00a4e5a9cc55c2ad HEAD   # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\asio-auto2-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
cargo test -p soundcraft-ui-egui --lib -- reset_tests signal_tests     # Mac: 12 + 6 passed
```
- The ASIO code was never compiled on the Mac (the ASIO SDK needs Windows). On the Mac, `cargo clippy -p soundcraft-playback --target x86_64-pc-windows-msvc` (without `asio`) is clean.
- Use the form of your earlier `--features asio` runs if this one is refused, and say which.
- If any build or clippy fails, **stop** and send the full output.
- `cargo xtask ci` (plain target `C:\sc\asio-auto2-target`) can run at the end. It is not needed for the gate.

**Harness:**
```
New-Item -ItemType Directory -Force $T, $TS | Out-Null
Copy-Item C:\sc\asio-auto2\wintest-tools\* $T -Exclude scenarios
Copy-Item C:\sc\asio-auto2\wintest-tools\scenarios\* $TS
```
- `$T` holds the quick gate (`asio_gate.py`, `sclib.py`, `take_place.py`, `mon_reapply.py`; numpy), unchanged from `asio-auto`.
- `$TS` holds the scenario harness (`scen.py`, `sclib.py`, `wavio.py`, `run_head.ps1`, `summarize.py`, `stress.py`; standard library only; S5 needs `winocr` + `pillow` as before).

## 2. Fixed host path and the ASIO4ALL profile

1. Close every SoundCraft.
2. Copy `C:\sc\asio-auto2-asio-target\release\soundcraft.exe` to `$EXE`.
3. Run `& "$HOSTDIR\restore.ps1"`, then `& "$HOSTDIR\verify.ps1"`. If verify fails, stop and report.

## 3. Quick gate first (about 3 minutes), unchanged from asio-auto

```
foreach ($r in 1,2,3) { & $py $H\audio_lock.py $py $T\asio_gate.py $EXE "$R\quick-r$r" s0 s2 }
```
- Same lines and pass rules as `asio-auto` (`S0-*`, `S2-*`). This head must not change them: at 48 kHz the Model 12 delivers a signal, so no silence text may appear.
- **New:** every `audio input silent` line in `app.log` during the gate is a FAIL (a false positive). Grep for it:
  ```
  Select-String -Path "$R\quick-r*\app.log" -Pattern "audio input silent|audio input signal"
  ```
  Expect only `audio input signal: “ASIO4ALL v2” delivers a signal at 48000 Hz`.
- If the quick gate fails: **stop here**, and send `$R\quick-r*\` back.

## 4. S3 and the silence checks (about 8 minutes), then the full table

```
& "$TS\run_head.ps1" -Exe $EXE -Out "$R\scenarios\auto2" -Label "auto2 196d00be" -HostDir $HOSTDIR -Smoke "$env:USERPROFILE\sc-smoke\run_smoke_win.py" -Py $py -Lock "$H\audio_lock.py" -Only S3,S3x
```
Then the rest, if S3 ran (pass or fail; the table tells whether anything else changed):
```
& "$TS\run_head.ps1" -Exe $EXE -Out "$R\scenarios\auto2-rest" -Label "auto2 196d00be" -HostDir $HOSTDIR -Smoke "$env:USERPROFILE\sc-smoke\run_smoke_win.py" -Py $py -Lock "$H\audio_lock.py" -Only S0,S1,S2,S4,S5,S7 -S1Launches 1
```
(S6 is left out: about 32 minutes, and no part of it changed. Run it only if time allows: `-Only S6`.)

### What the scenarios do

**S3 (×2, `S3-r1`, `S3-r2`).** Saved at 48k/256, monitoring on In 3.
1. A base take.
2. **Apply 44.1 kHz**, watched 5 s; then a 6 s take.
3. If SoundCraft went back to 48 kHz on its own: **Apply 44.1 kHz again** (the user insists), watched 5 s; then a take.
4. **Apply 48 kHz**, watched 5 s; then a take.

**S3x 44100 / 48000.** Launch with ASIO4ALL saved at that rate (no earlier signal in this run, so nothing to go back to); watched 5 s from the control port; then a take.

### New checks (in every scenario, from `judge_event` / `judge_take`)

- `<event>/silence-said` (intuitive). When the input is silent (`input.signal` = `silent`, or the `audio input silent` log line): the status line says "silence" **and** a rate (`… kHz`) within **2 s** of the event.
- `<event>/no-false-silence` (intuitive). When the input is not silent: the status never says silence/silent at 0.5/2/5 s.
- `<take>/silent-take-said` (intuitive):
  - A take with no pulses and > 99 % exact zeros must be said to be silent on the status line 1 s after Stop (no plain "Recorded N clip(s)").
  - A take with pulses must not be called silent.
- Each event also logs `signal (t s, signal, rate)` transitions, when silence was said, and `fell back` (count of `going back to` lines).

### Expected on the Model 12

| Run / step | Expected |
|---|---|
| S3 base (48k) | `no-false-silence` PASS; 12/12-style take; `signal` heard |
| S3 rate44100 | input silent ~1.1–1.4 s after the Apply (after ASIO4ALL's reset and our reopen); `going back to 48000 Hz`; status at 2 s = the "went back to 48 kHz" text → `silence-said` PASS; rate at end 48000; the take records **pulses** (at 48 kHz) → `take` PASS, `silent-take-said` PASS (not silent) |
| S3 rate44100-again (the user insists) | silent again; **no** second fallback (rate stays 44.1); status "delivers only silence at 44.1 kHz … choose 48 kHz …" by 2 s → `silence-said` PASS. The take is silent (expected) and its status after Stop says "…but the audio is silent…" → `silent-take-said` PASS. Its pulses are INFO only. |
| S3 rate48000 | signal heard; `no-false-silence` PASS; pulses |
| S3x 44100 | silent at launch; no fallback (nothing heard yet in this run); status "delivers only silence at 44.1 kHz … choose 48 kHz (the session rate) …" within 2 s of the control port; take silent and said to be silent |
| S3x 48000 | heard; no silence text |
| S0, S1, S2, S4, S5, S7 | as on `asio-auto`, plus `no-false-silence` PASS everywhere and no `audio input silent` line |

If the Model 12 does **not** deliver all-zero on every channel at 44.1 kHz (for example noise on some channels), `silence-said` will not fire and `silent-take-said` will FAIL on a dead In 3. That is a real finding: report the `signals` lines and the take's `zero_fraction`.

## 5. Restore and report

1. Close every SoundCraft; run `restore.ps1` and `verify.ps1`; record the result.
2. Look only (Cancel, no change): the Model 12 recording and playback endpoints' Default Format must still be 2 channels, 48000 Hz.
3. Report:
   - the steps SHA;
   - build, clippy and test results with `--features asio`;
   - the quick gate table and its silence grep;
   - `summary.md` of `auto2` and `auto2-rest`;
   - for every S3/S3x event: the `signal` transitions, `silence said after`, `fell back`, and the status at 0.5/2/5 s;
   - for every take: `status_after_stop`, pulses, and `zero_fraction`;
   - every `audio input silent`, `going back to`, `left to the user`, `ERROR` and `panicked` line in full;
   - what the Model 12's front panel showed during S3.

Copy `E:\soundcraft2026\results\asio-auto2\` back as `asio-auto2-win\`. No GitHub writes.

## Mac reference (Core Audio, RME UFX)

At `196d00be`: fmt, clippy (also the msvc target) clean, `cargo xtask ci` 7/7, `signal_tests` 6/6, `reset_tests` 12/12; S3 with the hook ×2 PASS (status 0.5 s after the Apply to 48 kHz is not the silent-take message). Everything below was measured at `ed57cef1`:


- `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, and `cargo clippy -p soundcraft-playback --all-targets --target x86_64-pc-windows-msvc -D warnings` are all clean.
- `cargo xtask ci` 7/7. `signal_tests` 6/6, `reset_tests` 12/12, and the new `record` test passes.
- **Smoke** (`mac/smoke-final/`): checks 1–9 and 11 PASS; 10 and 12 SKIP (fields not in this head).
  - The UFX input was heard at 44.1, 48 and 96 kHz.
  - No `audio input silent` line anywhere: no false positive.
- **Scenarios** (`mac/scen3/`, UFX In 5, the same `scen.py`):

  | Run | Result |
  |---|---|
  | S3 with `SC_TEST_SILENT_INPUT_RATE=44100` (×2) | PASS/PASS. Core Audio needs about 2.3 s to switch the UFX rate before any input runs. Then the input is silent ~1.0 s after its open → `going back to 48000 Hz`. The status keeps the "went back to 48 kHz" text, also over the reset the reopen brings. The take has 12/12 pulses at 48 kHz. "44.1 again": no second fallback; silence said 0.97 s after the input's open; the take is silent and said to be ("…but the audio is silent…"). |
  | S3x 44100 with the hook | silence said 1.46 s after launch (0.96 s after the input opened), suggesting 48 kHz. Take silent and said; INFO `silent-input`. |
  | S3, S3x 44100, S3x 48000 without the hook (the UFX really runs 44.1 kHz) | `no-false-silence` PASS everywhere; every take 12/12 pulses, "Recorded 1 clip(s)". |

- One data FAIL, not from this change:
  - The monitor echo at 44.1 kHz on the UFX is missing (S3 `round-trip`: 0–1 of 12).
  - The unchanged base `2c73e7cd` shows the same (`mac/scen2/S3-base-2c73e7cd`: 1 of 12).
  - It is a #1737 monitor-path matter at a resampled device rate, outside this build.
