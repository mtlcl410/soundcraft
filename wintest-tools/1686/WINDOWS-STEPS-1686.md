# Windows steps 1686: re-measure the Model 12 MAIN USB residual step at 256 frames

## What this head is

| | Full SHA | What |
|---|---|---|
| #1669 head | `b7042789c9a859f8f6f1129a6e69f7854f3f0ae7` | External MIDI Clock follow, PR #1669 as of 2026-11-29 (main `865baa99` merged) |
| + #1634 | `0585deb2` (merge) | #1634 head `5dc33911`: packed 24-bit PCM (Model Mixer ASIO offers only I24) and the shared ASIO capture (input opens on the device the output holds) |
| + witnesses | `22397765` | TEST ONLY: `SC_TEST_MAIN_AT=8` puts the stereo main mix on ASIO 9/10; `SC_OUTPUT_WITNESS` / `SC_ASIO_WITNESS` write ASIO 9/10 and input 11/12 per callback from a background thread (the 11-21 diagnostic, recreated) |
| Steps head | tip of `wintest/1686-remeasure` | the above + this folder (`wintest-tools/1686/`), no other change |

Build from the tip: its Rust code is `22397765`'s, byte for byte.

**What this run answers.** On 11-21 (head `2b53c7e6` + #1634/#1635 routing, local build `67ee2584` + the witness), 1 of 12 takes at a verified 256-frame buffer showed a 455.46-count step in the residual between ASIO 9/10 and MAIN USB 11/12: the **first exact start after the second stream open** (`repeat2-256/exact-a`, right channel). The other 11 were 2.06–2.54. At that time the Model 12 was behind the front-panel ASMedia hub. Now it is on the rear Intel port. Does the step come back? Report the count per condition even if it does not recur.

**Routing difference from 11-21:** this head does not carry the named-output routing (#1635 then, now #1768/#1778, which conflict with #1669). `SC_TEST_MAIN_AT=8` opens 10 output channels and writes the main mix to channels 9/10, with 1–8 silent. The PCM reaching ASIO 9/10 is the same, and the output witness reads those two channels. On 11-21 the output was also opened at 10 channels.

**TEST ONLY.** Fork branch only. Never push to it, never open a PR from it, post nothing to GitHub. Report back here only. Do not press Reconnect, and do not change any Windows sound setting, ASIO4ALL profile or RME setting. **The user changes the Model 12 rate and the TASCAM panel buffer (section 0), and changes them back afterwards.**

**Results** go to `E:\soundcraft2026\results\1686\`.

**Environment** (one PowerShell for every step):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$env:USERPROFILE\sc-smoke\helpers\1686"; $R="E:\soundcraft2026\results\1686"
$EXE="C:\sc\1686-asio-target\release\soundcraft.exe"
New-Item -ItemType Directory -Force $T, $R | Out-Null
```

## 0. Hardware and the user's settings (check, do not change yourself)

- Model 12 on the **rear** Intel USB port, no hub. Roland UM-ONE: Model 12 **MIDI OUT (DIN)** → UM-ONE **IN**, UM-ONE USB to the PC.
- Model 12 mixer as on 11-21: **CH 9/10 set to PC and assigned to MAIN**. CH1/CH2 may stay LIVE. Same fader positions as on 11-21 if known. Use this mixer state for every take. MAIN must not clip (the harness reports clipped return frames).
- Model 12's own MIDI Clock/MTC output: off, as on 11-21. The computer sends the only clock.
- The user sets, before step 3: **Model 12 sampling frequency 44.1 kHz** and **TASCAM Model 12 settings panel buffer 256**. Record what both were before (the user tells you, or read them in the panel) in `$R\settings-before.txt`.
- **Close every program that uses Model Mixer ASIO** (it takes one ASIO client): other SoundCraft builds, DAWs, ASIO4ALL hosts, and the earlier monitor scripts. Leave the RME UFX connected and unused.

## 1. Build (Developer PowerShell)
```
git -C C:\soundcraft fetch fork wintest/1686-remeasure
git -C C:\soundcraft worktree add --detach C:\sc\1686 fork/wintest/1686-remeasure
cd C:\sc\1686
git log -1 --format=%H                                       # record it
git diff --stat 22397765 HEAD                                # expect only wintest-tools/1686/ files
$env:CARGO_TARGET_DIR="C:\sc\1686-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio            # expect 0 failures
Get-FileHash $EXE -Algorithm SHA256                          # record it
```
A build error means the #1634 merge's ASIO-only code (`Player::asio_device`, `open_input`) needs fixing. The Mac cannot build `--features asio` (it lacks MSVC). **Stop** and send the full output. Clippy is not part of this test branch.

## 2. Tools and self-test
```
Copy-Item C:\sc\1686\wintest-tools\1686\* $T
& $py -c "import numpy; print(numpy.__version__)"
& $py $T\residual.py selftest                                # expect: SELFTEST PASS
& $py -c "import rtmidi" 2>$null; $LASTEXITCODE              # 0 = the optional UM-ONE capture is on; 1 = off (fine)
```
The self-test builds a synthetic take: a clean copy delayed by 1326 frames through a 2×2 gain. The clean copy must stay below 16 counts. A one-sample +300 glitch, a one-sample slip and a 64-sample mute must each be flagged, and a 6-count blip must not. Send the printed lines.

## 3. Accompaniment: the 11-21 project, else the fallback WAV
```
Get-ChildItem E:\ -Recurse -Filter "Back to the Chorus.scraft" -ErrorAction SilentlyContinue | Select-Object FullName, Length, LastWriteTime
Get-ChildItem E:\ -Recurse -Filter "Crash.wav" -ErrorAction SilentlyContinue | Where-Object FullName -like "*chorus-direct-asio*" | Select-Object FullName, Length
Test-Path E:\S-MU2000-windows-x64\plugins, E:\S-MU2000-windows-x64\roms
```
**A. Project found** (prefer the copy under `...\g11-hardware\chorus-direct-asio\session\`, which the 11-21 direct-ASIO runs opened) **and both S-MU2000 paths exist:** copy that `session` folder (the `.scraft` and its `Audio Files`) to `$R\project`. Use the copy, so the original is never saved over:
```
Copy-Item "<...>\chorus-direct-asio\session" $R\project -Recurse
$SRC = @("--project", "$R\project\Back to the Chorus.scraft", "--crash", "<...>\chorus-direct-asio\Crash.wav", "--plugins", "E:\S-MU2000-windows-x64")
Get-FileHash "$R\project\Back to the Chorus.scraft" -Algorithm SHA256
```
**B. Otherwise, use the fallback** and say so in the report. Generate it with `make_accompaniment.py`: eight bars of 4/4 at 120 BPM and 48 kHz with bass, kick, snare and hats, and one crash at exactly 8.000 s with the first eighth of bar 5 otherwise clear, as in the 11-21 project:
```
& $py $T\make_accompaniment.py $R\fallback
$SRC = @("--wav", "$R\fallback\accompaniment-8bars-120bpm-48k.wav", "--crash", "$R\fallback\crash.wav")
Get-FileHash $R\fallback\*.wav -Algorithm SHA256
```
Both are 48 kHz sessions played on the 44.1 kHz device, as on 11-21. Session time is resampled to the device in the callback.

## 4. Two stream opens × (4 exact + 2 late)

Each `run_1686.py` launch makes a fresh process, so it counts as one stream open. Each launch:
1. Starts the build with the witnesses on.
2. Opens Model Mixer ASIO for output and input at 44.1 kHz / 256.
3. Turns on Clock follow from `UM-ONE` (coast).
4. **Stops unless both directions run at exactly 256 frames** (written to `actual.json`).
5. Runs `exact-a` (SPP 64, 8.000 s), `late-a` (SPP 65, 8.125 s), `exact-b`, `exact-c`, `late-b`, `exact-d`, the same order as on 11-21. Each take sends SPP, then Continue after 0.5 s, then 144 Clocks at 120 BPM, then Stop. The messages go to the `Model 12 MIDI` port, then DIN OUT, then the UM-ONE, then SoundCraft.
```
& $py $T\run_1686.py --exe $EXE --out $R --open open1 @SRC
Start-Sleep 10
& $py $T\run_1686.py --exe $EXE --out $R --open open2 @SRC
```
- Each run takes about a minute. Do not touch the PC or the Model 12 while it runs.
- If it stops at "callbacks are not 256 frames": send `actual.json` and `run.log`, and do not continue. The panel buffer or the rate is not what the run needs.
- If it stops at "output did not open as Model Mixer ASIO": send `run.log` and `desktop.log`.
- If it stops at "SPP ... did not reach SoundCraft": check the cabling in section 0 and that `Model 12 MIDI` is listed in the run.log MIDI outputs. Send `run.log`.
- Any other stop: send the folder's `run.log`, `desktop.log` and the traceback.

## 5. Analysis
```
& $py $T\residual.py analyse $R\open1 $R\open2 --detail       # writes $R\residual-summary.json
```
Per take, it aligns the two WAVs once, fits a stereo gain, subtracts the predicted MAIN from the return, and reports the largest step between consecutive residual samples on either channel. A take is flagged above 16 counts in 16-bit PCM. It also counts low-level windows: 64 samples whose observed RMS is below 20 % of predicted while the predicted RMS is above 30. Positive controls run on copies of every take: a 64-sample mute and a +256 spike. `controls ok` must hold for every take. For a flagged take, `--detail` lists the median local lag before and after each flagged step.

## 6. The user restores the Model 12
The user sets the Model 12 back to the rate it had (48 kHz for the ASIO4ALL profile) and the TASCAM panel buffer back to the value in `settings-before.txt`. Record the restored values in `$R\settings-after.txt`.

## 7. Report (here, not on GitHub)
1. Build SHA (`git log -1`), exe SHA-256, `cargo test` result, the self-test lines.
2. Accompaniment used: A (path + SHA-256) or B (fallback + SHA-256 of both WAVs).
3. Settings before/after (rate, panel buffer), and the Model 12 USB port.
4. One row per take (12 rows): open, take, SPP, peak step (counts, channel, time), steps > 16, low-level windows, lag (frames), controls ok, serial gaps in/out, max callback interval in/out (expected 5.805 ms), crashes out/in (exact 1, late 0), final transport playing (expect false). Most of this is in `residual-summary.json` and `<take>.json`.
5. For any flagged take: the `local_lags` block from `residual-summary.json`.
6. Zip `$R` without the `*.bin` files (keep those on E:) and say where the zip is.
