# Windows steps: recorded MIDI placed where it was heard (#1893)

> **Round 1 (done 12-01).** Round 2 is `WINDOWS-STEPS-1893-WASAPI.md`. The WASAPI expectation below (an under-report) turned out wrong: cpal's WASAPI report over-counts (2250–2650 samples), and the new head no longer takes it.

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Fix | `0c537248a2715b8dc5f6411f193adc2786ad778f` | `wintest/1893-midi-latency` | the PR head: on `origin/main`, not stacked |
| ASIO test head | `c1265b95bc5239ffa303a0d4cadf7839f5b2d123` | `wintest/asio-1893` | the fix merged with #1737 (`e58a5b1b`, which has #1735/#1736). **Test only**, never a PR. `main` doesn't record on ASIO4ALL (the input opens after the output), so ASIO needs #1737 |
| ASIO control | `e58a5b1b6744833ac444a362b013201730b6bba2` | `work/g01-monitor` | #1737 without the fix: the ASIO "before" |
| main | `bb486228cd02001644ba239c65a0194cd7573851` | `origin/main` | the WASAPI "before" |

PC: Windows 11, TASCAM Model 12 over USB. ASIO4ALL v2 2.22, with the profile "Model 12 only / 48 kHz / 256" kept for the fixed host path `E:\soundcraft2026\asio-host\soundcraft.exe`. The loop is cabled as on 2026-11-29: Model 12 SUB OUTPUT L → cable → ch 3 input → In 3. Only look at it; don't change it. Results go to `E:\soundcraft2026\results\1893-midi-latency\`.

**Unattended.** Use the control port only (`--control 0`). Don't change Windows sound settings, the endpoint format, the Model 12 mixer or the ASIO4ALL panel. No GitHub writes: report back only.

Mac result (Core Audio, UFX, same harness): main is late by 73 / 267 / 1022 samples at 64 / 256 / 1024; the fix is at −57 / −57 / −61. The change equals Core Audio's output latency (buffer + 65) within 6 samples. With #1737 merged (this ASIO test head), the audio take of the same pass is at +1 sample and MIDI at −57..−74.

## What the fix does (what to look for)
A recorded MIDI event goes to the render position, less its age, **less the output latency the output stream reports** with each callback (cpal: playback instant − callback instant). Before the fix, a take played on the heard beats landed late by about that latency. After the fix it lands near 0.

The shift equals the driver's report, so each result is only as good as that report:
- ASIO reports the driver's figures.
- **WASAPI shared under-reports** (`docs/hardware-parity.md`). A late residual on WASAPI equal to the output side of that under-report is a WASAPI reporting finding, not a failure of this change. Record it.

Neither main nor the fix head shows the figure in `ui.audio_device`; it needs #1735. The ASIO test head has #1735, so its `latency.output` is the figure for ASIO. For WASAPI, also launch the ASIO test head's **non-ASIO** build once per buffer and record its `latency.output` (step 4.1).

## 1. Build (Developer PowerShell)
```
git -C C:\soundcraft fetch origin main
git -C C:\soundcraft fetch fork wintest/1893-midi-latency wintest/asio-1893 work/g01-monitor
git -C C:\soundcraft worktree add --detach C:\sc\m1893-fix  0c537248a2715b8dc5f6411f193adc2786ad778f
git -C C:\soundcraft worktree add --detach C:\sc\m1893-asio c1265b95bc5239ffa303a0d4cadf7839f5b2d123
git -C C:\soundcraft worktree add --detach C:\sc\m1893-ctl  e58a5b1b6744833ac444a362b013201730b6bba2
git -C C:\soundcraft worktree add --detach C:\sc\m1893-main bb486228cd02001644ba239c65a0194cd7573851
foreach ($h in "fix","asio","ctl","main") { git -C C:\sc\m1893-$h log -1 --format=%H }
cd C:\sc\m1893-fix
$env:CARGO_TARGET_DIR="C:\sc\m1893-fix-target"; cargo build --release -p soundcraft
$env:CARGO_TARGET_DIR="C:\sc\m1893-fix-target"; cargo test -p soundcraft-playback --lib
$env:CARGO_TARGET_DIR="C:\sc\m1893-fix-target"; cargo xtask ci
cd C:\sc\m1893-main; $env:CARGO_TARGET_DIR="C:\sc\m1893-main-target"; cargo build --release -p soundcraft
cd C:\sc\m1893-asio
$env:CARGO_TARGET_DIR="C:\sc\m1893-asio-target";      cargo build --release -p soundcraft
$env:CARGO_TARGET_DIR="C:\sc\m1893-asio-asio-target"; cargo build --release -p soundcraft --features asio
$env:CARGO_TARGET_DIR="C:\sc\m1893-asio-asio-target"; cargo test -p soundcraft-playback --lib
cd C:\sc\m1893-ctl; $env:CARGO_TARGET_DIR="C:\sc\m1893-ctl-asio-target"; cargo build --release -p soundcraft --features asio
```
Check each printed SHA against the table. **Expect:**
- At the fix head, every `soundcraft-playback` test passes, including the eight new ones:
  - `recorded_midi_is_placed_where_it_was_heard_…`
  - `the_output_latency_is_counted_at_the_transport_speed`
  - `midi_played_before_the_first_beat_of_a_pass_from_stop_is_heard_at_its_start`
  - `a_pass_ended_on_the_fly_ends_where_it_was_heard`
  - `loop_recording_puts_what_was_heard_before_the_loop_went_round_…`
  - `a_loop_pass_stopped_before_the_player_heard_the_loop_go_round_…`
  - `a_loop_played_from_inside_keeps_what_is_heard_before_that_point_in_later_rounds`
  - `the_output_latency_is_the_last_plausible_report_of_the_stream`
- `cargo xtask ci` 7/7.
- The ASIO test head's playback tests also pass.

Record each result. On a build failure, stop and send the full output.

## 2. loopMIDI port (KB)
python-rtmidi can't create virtual ports on Windows.
- If loopMIDI isn't running with a port named `m14src`, start loopMIDI, type `m14src` in "New port-name" and click "+". This is one action in loopMIDI's own window; it touches no system setting.
- If loopMIDI isn't installed, stop here and say so. Don't install it unattended.
- Check: `py -c "import mido; print(mido.get_output_names())"` lists a name containing `m14src`.
- In SoundCraft, the `keys` track's input is `MIDI:*:m14src`. If the app lists the port with an index suffix, use the name exactly as `setup.midi_input_devices` / the track input list shows it.

## 3. Helper `m14win.py`
Port `~/sc-results4/overnight-1130/midi-latency/m14/tools/m14.py`. Copy it with `sclient.py` from the Mac.
- **Clock:** `hosttime()` → `time.perf_counter()` (QueryPerformanceCounter, the clock behind PortAudio's WASAPI stream times). The self-loop checks it.
- **MIDI out:** `mido.open_output(<the name containing "m14src">)` (no `virtual=True`).
- **Devices:**
  - `UFX` → the Model 12 entry of the `Windows WASAPI` host API in `sd.query_devices()`.
  - `"system": "CoreAudio"` → `"WASAPI"` or `"ASIO"`, from `SC_SYSTEM`.
  - The output and input names → `SC_DEV`.
  - `In 5` / `data[:, 4]` → `In 3` / `data[:, 2]`.
- **Probe:** drop `probe()`. Log `ui.audio_device`'s full answer instead: buffer asked, `device.buffer_size`, `latency` if present. Send the same call a second time 1 s later and log that answer too: the first can show `latency.output: null`.
- **Mode `grid`** (new, for ASIO, where the script can't capture the Model 12):
  - No `Capture` and no click prediction.
  - Pass C sends the 24 notes on a fixed 0.5 s grid with the same dither, starting 2 s after `transport.record`.
  - Keep pass F as is.
  - The result per pass is `recorded − E(t_send)` (the `offE` list; E(t) is the polled engine position), whose median moves by exactly the applied shift between heads.
- `BASE` → `E:\soundcraft2026\results\1893-midi-latency\<host>\<head>`. Set `M14_HEAD_DIR` to the head's worktree.

## 4. WASAPI
1. Look only (Cancel, no change): Sound › Recording › Model 12 › Advanced › Default Format. Write the channel count into `steps.txt`.
2. Reported latency: for buffers 64, 256 and 1024, launch the **ASIO test head's non-ASIO build** (`C:\sc\m1893-asio-target\release\soundcraft.exe`) with a fresh config. Run `session.new` at 48 kHz, then `ui.audio_device {"system":"WASAPI","output":"Model 12…","input":"Model 12…","sample_rate":48000,"buffer_size":N}`. The first answer can show `latency.output: null`: the output hasn't called back yet. That happened on the Mac. Wait 1 s, send the same `ui.audio_device` call again (same parameters, so nothing reopens), and record `device.buffer_size` and `latency.output`/`input` from that second answer. Shared mode may ignore the buffer: record what runs.
3. **If the capture endpoint has 3 or more channels** (In 3 reachable), run the full capture method (with click):
```
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$env:SC_SYSTEM="WASAPI"; $env:SC_DEV="Model 12"
foreach ($h in "main","fix") {
  $env:M14_HEAD_DIR="C:\sc\m1893-$h"
  py $H\audio_lock.py $py m14win.py C:\sc\m1893-$h-target\release\soundcraft.exe 64 256 1024 64 256 1024
}
```
   **If it has 2 channels** (as left on 2026-11-29), In 3 can't open in Shared mode. Don't change the endpoint. Run the same commands with `grid` as the first argument after the exe (no capture). Write "absolute placement not measurable on WASAPI without changing the endpoint (user decision)" in `steps.txt`.
4. **Expect:**
   - Capture method: on main the offset ≈ the output latency (it grows with the buffer). On the fix, ≈ 0 plus WASAPI's output under-report.
   - Both methods: the change main → fix in the median of `offE` equals `latency.output.samples` (from 4.2) within 25 samples (one tick) at each buffer actually running.

## 5. ASIO4ALL
For each head, in the order `asio` (fix + #1737), then `ctl` (#1737 alone):
1. Copy `C:\sc\m1893-<head>-asio-target\release\soundcraft.exe` to `E:\soundcraft2026\asio-host\soundcraft.exe`.
2. Run `restore.ps1`, then `verify.ps1`. If verify fails, skip ASIO for that head and report.
3. Smoke check 25 (Model 12 held by ASIO4ALL). Note PASS/FAIL.
4. Under the audio lock, `grid` mode, buffers 64, 256 and 1024, twice:
```
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:M14_HEAD_DIR="C:\sc\m1893-<head>"
py $H\audio_lock.py $py m14win.py E:\soundcraft2026\asio-host\soundcraft.exe grid 64 256 1024 64 256 1024
```
   ASIO4ALL may keep its panel's 256 whatever is asked: record `device.buffer_size` per run.
5. Run check 25 again. Claim "Model 12" for a head only if check 25 passes both before and after. Otherwise write "ASIO4ALL (device not verified)".
6. Also record, per run, the `cap` track's click position − beat (in-band audio round trip, In 3) next to `latency.input + latency.output` (the ASIO test head has #1736's placement, so `cap` should land near 0). This shows whether ASIO4ALL's figures can be trusted.

**Expect (ASIO):** the change ctl → asio in the median of `offE` equals `latency.output.samples` within 25 samples at each running buffer.

The absolute placement on ASIO (a player on the heard beats) needs a second capture device, because ASIO4ALL holds the Model 12. That is not unattended: write "absolute not measured on ASIO" and go on.

## 6. Report back
For each host, head and buffer (asked / running):
- `latency.output` / `input`
- 24/24 and 12/12 recorded
- the median, mean and sd of `offE` (C and F), and of `OFFSET` (capture method only)
- the self-loop ADC − DAC (capture method)
- the `cap` round trip
- the change between heads against `latency.output.samples`
- check 25 before and after (ASIO)

Also send:
- every WARN/ERROR line of the app logs
- the last 50 lines of the app log on any crash or missing note
- the result folders, copied back as `1893-midi-latency-win\`
