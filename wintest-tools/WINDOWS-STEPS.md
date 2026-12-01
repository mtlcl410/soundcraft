# Windows steps: driver error compensation on ASIO4ALL (Model 12)

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Feature head | `6fa6f0a7698b53edf7a1c4f429602131d5fb8a59` | `feat/driver-error-compensation` | #1736 (`f5944558`) + the #1893 fix (`0c537248`) + the driver error compensation. The future PR |
| ASIO test head | `5f427195488cb7813c1c6df0dbe9eddb5c9cb05f` | `wintest/dec` | the feature head merged with the ASIO auto build (`wintest/asio-auto` `2c73e7cd`: #1737 + #1775 + reset fixes). **Test only**, never a PR. Recording on ASIO4ALL needs #1737 |
| Steps head | the tip of the branch (one commit on the ASIO test head) | `wintest/dec-steps` | the ASIO test head + `wintest-tools/` only (this file, `dec_win.py`, `sclib.py`, `take_place.py`) |

Build from the **steps** branch: its Rust code is the ASIO test head's, byte for byte.

**TEST ONLY.** These are fork branches. Don't push to them, don't open a PR from them, and post nothing to GitHub. Report back here only.

**PC and cabling** (as before): Windows 11, TASCAM Model 12 over USB. ASIO4ALL v2 2.22 with the profile "Model 12 only / 48 kHz / 256" for the fixed host path `E:\soundcraft2026\asio-host\soundcraft.exe`. **In 3 is the analog loopback** (SUB OUT L → ch 3). loopMIDI has a port named `m14src`, as in the #1893 round. Don't change any Windows sound setting, endpoint format, Model 12 mixer or ASIO4ALL setting. Don't unplug anything. If the RME UFX is also connected tonight, leave it: the restored profile keeps ASIO4ALL on the Model 12 only, and check 25 proves it.

**Results** go to `E:\soundcraft2026\results\dec\`.

## What this tests
Setup › Playback Engine › Driver error compensation (`ui.audio_device {"driver_error": {"input": N, "output": M}}`) moves:
- audio takes earlier by **N + M**;
- recorded MIDI earlier by **M** only.

It is kept per audio system and device choice. ASIO4ALL's reports miss the Model 12's round trip by about **645 samples** at every buffer (ANALYSIS-1201: In 3 lands about +645 late with #1736's placement). The questions:
1. **Q1:** With compensation 0, is everything placed as before (In 3 ≈ +645)?
2. **Q2:** With input = 645 (the measured audio total, the documented default split), does In 3 land ≈ 0 at 64, 256 and 1024?
3. **Q3:** Does an output share of 200 move MIDI by 200, and audio not at all (the total stays 645)?

Mac reference (UFX, Core Audio, feature code `85048a2a`): compensation (300, 200) moved audio by exactly −500 and MIDI by −200 at 64/256 (−177 at 1024, one 25-sample tick). 0 placed as before.

## Environment (one PowerShell for every step)
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; $env:MIDI_PORT="m14src"
$env:DEC_TOTAL="645"; $env:DEC_OUT="200"
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\dec"; $R="E:\soundcraft2026\results\dec"; $EXE="E:\soundcraft2026\asio-host\soundcraft.exe"
```

## 1. Build and tests (Developer PowerShell)
```
git -C C:\soundcraft fetch fork wintest/dec-steps
git -C C:\soundcraft worktree add --detach C:\sc\dec fork/wintest/dec-steps
cd C:\sc\dec
git log -1 --format=%H                 # record it; its parent must be the ASIO test head
git diff --stat 5f427195488cb7813c1c6df0dbe9eddb5c9cb05f HEAD          # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\dec-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
$env:CARGO_TARGET_DIR="C:\sc\dec-target"; cargo test -p soundcraft-ui-egui driver_error
```
**Expect:**
- The playback tests pass, among them `the_heard_lag_adds_the_output_latency_the_driver_leaves_out` and `the_output_share_of_the_driver_error_compensation_moves_recorded_midi_by_exactly_that_much`.
- `driver_error` runs 5 tests in ui-egui: 3 lib, 2 integration (one of them kittest).
- clippy is clean.

If a build or clippy fails, **stop** and send the full output. `cargo xtask ci` (plain target `C:\sc\dec-target`) can run at the end. It is not needed for steps 2–4.

**Harness.** Copy `C:\sc\dec\wintest-tools\*` to `$T`. It needs numpy and mido (the #1893 round's venv has both).

## 2. Fixed host path and the ASIO4ALL profile
1. Close every SoundCraft.
2. Copy `C:\sc\dec-asio-target\release\soundcraft.exe` to `$EXE`.
3. Run `E:\soundcraft2026\asio-host\restore.ps1`, then `verify.ps1`. If verify fails, stop and report.
4. Run smoke check 25 (Model 12 held by ASIO4ALL), the way the earlier ASIO rounds did. Note PASS/FAIL.

## 3. The runs (unattended, about 4 minutes per buffer)
```
py $H\audio_lock.py $py $T\dec_win.py $EXE "$R\r1" 64 256 1024
py $H\audio_lock.py $py $T\dec_win.py $EXE "$R\r2" 64 256 1024
```
(If your `audio_lock.py` takes another argument form, use the one from the earlier ASIO rounds. Wrap only once.)

Each buffer gets a fresh launch with a fresh config folder and a 48 kHz, 120 bpm session with the click on. It has a mono audio track "cap" on In 3 (output none) and an instrument track "keys" on `MIDI:*:m14src`, both armed. There are four record passes, each at its own place on the timeline:

| Pass | driver_error (input, output) | Audio "cap" expected | MIDI expected |
|---|---|---|---|
| A | (0, 0) | about +645 (ASIO4ALL's error; the "before") | the reference |
| B | (645, 0) | about 0 | as A |
| C | (445, 200) | as B | 200 earlier than A |
| D | (0, 0) | as A | as A |

In each pass the script sends 16 notes on a fixed 0.5 s grid through loopMIDI. ASIO4ALL holds the Model 12, so the script can't capture: MIDI is judged by `offE` = recorded − the polled engine position at the send time. Its absolute value includes the harness reference, so **only its change between passes is judged**. Audio is judged by the click on In 3 against the beat.

`log.txt` in each `b<buffer>` folder ends with a table:

| Line | PASS when |
|---|---|
| `MIDI-16` | 16/16 notes recorded in every pass |
| `CAP-CLICKS` | ≥ 20 clicks on In 3 in every pass |
| `AUDIO-ZERO-UNCHANGED` | D within 2 samples of A (**Q1**) |
| `AUDIO-SHIFT-EXACT` | A − B and A − C both 645 ± 2 (**Q3**, audio side) |
| `AUDIO-NEAR-ZERO` | \|B\| ≤ 48 samples (1 ms) (**Q2**) |
| `MIDI-ZERO-UNCHANGED` | A, B and D within 40 samples of each other (one tick plus the harness reference) |
| `MIDI-SHIFT-OUTPUT` | median(A, B, D) − C = 200 ± 40 (**Q3**, MIDI side) |

**Record per run and buffer:**
- `device.buffer_size`: ASIO4ALL may keep its panel's 256 whatever is asked. Judge each run at the buffer that ran.
- `latency.output` / `latency.input`.
- A/B/C/D `cap` medians and `offE` medians.
- The table.

**If `AUDIO-NEAR-ZERO` fails but the other lines pass:** A's median is the error at that buffer. Write it down. If A differs between buffers by more than ~20 samples, the error is not constant on this driver after all. Report the three A values: that is a finding about ASIO4ALL, not a failure of the feature. In that case also rerun with `$env:DEC_TOTAL` set to the A median of the buffer in question, and that buffer only.

## 4. After the runs
1. Run check 25 again. Claim "Model 12" only if check 25 passes both before and after. Otherwise write "ASIO4ALL (device not verified)".
2. Optional (a look only, no change): open the Playback Engine of the last build by hand once and check that the "Driver error compensation" row shows Input/Output fields. A screenshot is fine. Skip it if no one is at the PC.

## 5. Restore and report
1. Close every SoundCraft. Run `restore.ps1` and `verify.ps1`, and record the result.
2. Look only (Cancel, no change): the Model 12 recording and playback endpoints' Default Format must still be 2 channels, 48000 Hz.
3. Report:
   - the steps SHA and the build/clippy/test results;
   - check 25 before and after;
   - per run and buffer: the device line, the latencies, the A/B/C/D medians and the table;
   - every `ERROR`, `panicked`, `left to the user` and `Stream reset was requested` line in full.

Copy `E:\soundcraft2026\results\dec\` back as `dec-win\`. No GitHub writes.
