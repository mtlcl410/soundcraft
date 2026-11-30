# Windows steps: ASIO4ALL, can a user record with NO manual step? (#1737 + #1775 test head, unattended)

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `4768f12de0b963a8da0880bfcf029e9b5866d45c` | `wintest/asio-1737-1775` | #1737 `e58a5b1b` + #1775 with its apply-reset follow-up `a387ced2`, merged; one log-only commit; one zh-Hans catalog fix |
| Steps head | the tip of the branch (one commit on the code head) | `wintest/asio-1737-1775-steps` | the code head + one commit that only adds `wintest-tools\` (this file, `CONFLICTS.md`, the harness) |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**Why.** Overnight on ASIO4ALL, every head carrying #1737 ("open the input before the output") opened the input first. ASIO4ALL's reset request then arrived about 95 ms after the open, on the **input** stream, and dropped it. The status said "Audio input … unavailable". Record failed with "no audio input device" until one manual Reconnect.

#1775 reopens the devices by itself when a driver asks for a reset. Its follow-up makes a user's Apply/Reconnect clear the 10 s guard against a driver that keeps resetting. This head has **one** reopen path: #1737's (input first). It serves Apply, Reconnect and #1775's automatic reopen. A reset on the input stream triggers the reopen exactly as one on the output does. How the merge was resolved: `wintest-tools\CONFLICTS.md`.

**The question:** after one Apply of ASIO4ALL, does the input come back by itself, and does a take record the loopback with **no Reconnect**?

**Never send a Reconnect** in these steps: no `ui.reconnect_audio` command, no click on "Reconnect audio device". If the input stays dead, that is the result (FAIL). Record it with the logs and go on.

**PC and cabling** (as in the earlier ASIO rounds):
- Windows 11, TASCAM Model 12 over USB.
- ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256", kept for the fixed host path `E:\soundcraft2026\asio-host\soundcraft.exe`.
- **In 3 is the analog loopback** (Model 12 SUB OUT L → cable → ch 3).
- Do not change Windows sound settings, the endpoint format, the Model 12 mixer or the ASIO4ALL panel. Do not unplug anything.

**Results** go to `E:\soundcraft2026\results\asio-int\1737-1775\`.

**Every app launch** (the scripts do this themselves; for manual launches do it in the same shell):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
```
Set these three once in the PowerShell that runs every step below: they keep the update check away. Each script launch uses a fresh config folder inside its output folder.

**Environment for every script below:**
```
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\asio-1737-1775"; $R="E:\soundcraft2026\results\asio-int\1737-1775"; $EXE="E:\soundcraft2026\asio-host\soundcraft.exe"
```

---

## 1. Build and tests (Developer PowerShell)

```
git -C C:\soundcraft fetch fork wintest/asio-1737-1775-steps
git -C C:\soundcraft worktree add --detach C:\sc\asio-1737-1775 fork/wintest/asio-1737-1775-steps
cd C:\sc\asio-1737-1775
git log -1 --format=%H                # record it; its parent must be the code head
git diff --stat 4768f12de0b963a8da0880bfcf029e9b5866d45c HEAD # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\asio-1737-1775-target";      cargo xtask ci     # expect 7/7
$env:CARGO_TARGET_DIR="C:\sc\asio-1737-1775-asio-target"; cargo build --release -p soundcraft --features asio
```

**The ASIO code of this merge was never compiled on the Mac** (the ASIO SDK build needs Windows). So also, in the ASIO target dir:
```
$env:CARGO_TARGET_DIR="C:\sc\asio-1737-1775-asio-target"
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
```
If the feature syntax is refused, use the form of your earlier `--features asio` clippy runs and say which. **If any build or clippy fails, stop and send the full output.**

Targeted tests (first target dir, `C:\sc\asio-1737-1775-target`); Mac counts in brackets:
```
cargo test -p soundcraft-engine --lib -- a_take_that_began_before_playback_is_moved_earlier a_punch_cuts_the_moved_take a_take_may_begin_before_the_session_start loop_passes_follow_the_moved_take     # [4]
cargo test -p soundcraft-playback --lib -- the_input_opens_first_only_on_the_output_device the_devices_are_not_listed_where_the_order the_output_opens_on_the_device_found_before_the_input_opened latency:: a_first_capture_latched_without input_first_monitoring_keeps_every_frame clearing_the_ring_drops a_callback_after_a_half_speed_stop a_punch_during_loop_playback_keeps_the_round a_callback_at_the_loop_end_stamps the_output_callback_notes_when     # [29]
cargo test -p soundcraft-ui-egui --lib -- a_punch_keeps_recording_for_the_reported_round_trip a_punch_out_waits_for_its_tail a_new_pass_finishes_the_take_still_in_its_tail a_take_in_its_tail_is_finished without_device_timing_only the_autosaved_take_plan_carries reported_latency_uses configuration_recall_keeps_the_record_offset ui_set_refuses_a_record_offset     # [9]
cargo test -p soundcraft-ui-egui --test it -- the_reported_latency_is_null the_record_offset_is_set_by_command audio_device     # [9]
cargo test -p soundcraft-ui-egui --lib -- reset_tests     # [7], new: a_reset_on_the_input_stream_reopens_the_devices_without_the_user
cargo test -p soundcraft-playback --lib -- reset trouble shared_asio standalone_capture input_config output_sample cadence recovery     # [14]
```
- Record the test counts and the seven `ok`/`FAIL` lines of `cargo xtask ci`.
- If `cargo xtask ci` fails only in `midi::tests::a_virtual_device_is_found_heard_and_followed_when_it_goes_away`, run that test alone: it is a known flake while another MIDI sender is active. Record both results.

**Harness.** Copy `C:\sc\asio-1737-1775\wintest-tools\*` to `$T` (`%USERPROFILE%\sc-smoke\helpers\asio-1737-1775\`). It is self-contained: `sclib.py` (control-port client), `take_place.py` (WAV reader), `asio_gate.py` (steps 4 and 5), and `mon_reapply.py` (step 6). They need only numpy. They read the device from the environment block above, never send a Reconnect, and judge from data: log lines, the reported input latency, and the take.

## 2. Fixed host path and the ASIO4ALL profile

1. Close every SoundCraft.
2. Copy `C:\sc\asio-1737-1775-asio-target\release\soundcraft.exe` to `E:\soundcraft2026\asio-host\soundcraft.exe`.
3. Run `E:\soundcraft2026\asio-host\restore.ps1`, then `verify.ps1`. If verify fails, stop and report: no ASIO step below is valid without it.

## 3. Smoke, with check 25 (the Model 12 claim)

```
& $py $env:USERPROFILE\sc-smoke\run_smoke_win.py $EXE $R\smoke --system ASIO --device "ASIO4ALL" --name "asio-1737-1775 ASIO4ALL"
```
- Record the full PASS/FAIL table.
- Write "Model 12" for ASIO4ALL only if **check 25 PASSES** in this run. Otherwise write "ASIO4ALL (device not verified)" and say which device ASIO4ALL used.
- Compare the table with the asio-1965 head's ASIO4ALL table from the last round (#1737 without #1775). List every check that differs.
- Copy every `audio device reset:` and `audio devices opened:` line from the smoke's app logs into `steps.txt`. These are this head's log lines. `left to the user` is a WARN line; the smoke may count it as an unknown WARN. Say in which check it came.

## 4. THE KEY GATE: one Apply, no manual step

Three fresh launches (one script run each):
```
foreach ($r in 1,2,3) { py $H\audio_lock.py $py $T\asio_gate.py $EXE "$R\gate-r$r" gate }
```
If your `audio_lock.py` takes a different argument form, use it as for the smoke helpers.

What each run does:
1. Fresh launch. The default device opens (WASAPI). The script imports a pulse train (a −20 dBFS click every 0.25 s from 0.1 s, 20 s) on its own track to Main, so the loopback carries it, and adds a mono track "Gtr" on **In 3**, output none.
2. **One Apply:** `ui.audio_device {"system":"ASIO","output":"ASIO4ALL v2","input":"ASIO4ALL v2","sample_rate":48000,"buffer_size":256}`.
3. For 6 s after the reply, every 100 ms: `ui.audio_device {}` (`latency.input` / `latency.output`, `device.silent`) and `audio.health` (`health.callbacks`). This head has no `input.callbacks` field. The **input is live when `latency.input.samples` is a number**: the input stream reports it from its callbacks, and it goes back to null when the stream is lost.
4. It reads the app log lines in that window:
   - `audio devices opened: output … input opened first, with the output` (each open; a second one means SoundCraft reopened);
   - `input stream error: Stream reset was requested by the ASIO driver` (a reset on the input) or `audio stream error: …` (on the output), with the ms after the Apply was sent. The `audio devices opened` line is written after both streams opened, so a reset that lands during the open shows a negative "ms after the first open line": use the ms after the Apply;
   - `audio device reset: … reopening the devices on the next frame` (automatic reopen) or `… left to the user …` (the 10 s guard held it back).
5. Arms Gtr, records 2 s, stops, and reads the take: the clip on Gtr must hold the In 3 pulses.

**It never sends a Reconnect.** The status line is logged as info only: it can keep stale text.

Each run prints and writes into `log.txt` / `result.json`:

| Line | What it means |
|---|---|
| `G-RESET` (INFO) | the driver resets after the Apply: stream (`input`/`output`) and ms relative to the open line, or `none`; the `Apply …` line above it has the ms after the Apply |
| `G-REOPEN` | PASS: a reset came and SoundCraft opened the devices again by itself (2+ `audio devices opened` lines, no `left to the user`). INFO if no reset came |
| `G-INPUT` | PASS: `latency.input` is a number at the end of the 6 s and the output is not silent |
| `G-TAKE` | PASS: ≥ 1 clip on Gtr with ≥ 6 pulses in 2 s |

**The gate PASSES only if, in all three runs, `G-INPUT` and `G-TAKE` pass, with no Reconnect.** Expected with this head:
- a reset about 95 ms after the open on the input stream;
- one automatic reopen, about one frame later;
- the input live after it; the take with 6–8 pulses.

Also record, per run:
- the ms of each reset after the first open, and on which stream;
- the time from the reset line to the second `audio devices opened` line;
- whether **another reset followed the automatic reopen**. This is the open question. If ASIO4ALL also resets after the automatic, input-first reopen, that second reset is within 10 s, so it is `left to the user`, and `G-INPUT`/`G-TAKE` FAIL. Report that sequence with the full log lines: it decides the fix.
- every `ERROR`, `panicked`, `is not available; using the default` line in full.

If `G-TAKE` fails but `G-INPUT` passes, look at the take before calling it: is it silent (input dead), or does it have pulses below −30 dBFS (level)? Say which.

## 5. Apply ×3 within 10 s

```
py $H\audio_lock.py $py $T\asio_gate.py $EXE $R\apply3 apply3_rates apply3_same
```
Each scenario is a fresh launch:
1. One Apply at 48k/256, watched 3 s (`A3-FIRST`: the input is live).
2. A 12 s wait: past the 10 s guard of any automatic reopen the first Apply caused.
3. Three Applies, each watched 2 s (about 2.5–3 s apart, all within about 10 s): **44.1k / 48k / 44.1k** (`apply3_rates`) or **48k ×3** (`apply3_same`).
4. A 2 s take on In 3.

Expect:
- after **each** Apply, `A3-n` PASS: every reset is answered by an automatic reopen (a user's Apply clears the guard), never `left to the user`, and the input is live at the end of the 2 s;
- `A3-TAKE` PASS (≥ 6 pulses).

For `apply3_same`: if no reset follows a same-settings Apply, there is nothing to reopen. Record "no reset", and judge on the input and the take only.

Record per Apply: the resets (stream, ms), the opens, and `latency.input` at the end. The 44.1k take: also record its clip length and pulse spacing, to see that the take is at the session rate.

## 6. Monitor round trip on In 3 at 64 / 256: at launch and after an identical Apply while monitoring

Same method as the Mac overnight runs:
- 5 pulses at −20 dBFS, 1 s apart, on Main;
- a "monitor" track on In 3 at −20 dB with input monitoring on;
- a "cap" track recording In 3;
- round trip = the first echo after each pulse.

Case `base` is at launch. `reapply` sends an identical `ui.audio_device` while monitoring, waits 2 s (`SC_REAPPLY_WAIT`), then records.
```
foreach ($r in 1,2) { foreach ($b in 64,256) {
  py $H\audio_lock.py $py $T\mon_reapply.py $EXE "$R\mon\b$b-r$r" $b base reapply reapply
} }
```
Record per run:
- the `device` line (`buffer_size`, `buffer_running`): ASIO4ALL's profile is fixed at 256, so 64 may run at 256;
- `reported rt` (input + output latency);
- the five `trips` of each case, and `added` (trip − reported).

The reset/reopen log lines after each Apply are in `result.txt` as `log:` lines.

How to read it:
- `base`: #1737's claim on ASIO4ALL is `added` ≈ 0 (constant), one buffer less than main. A constant on every row is the driver's under-report, not #1737.
- `reapply`: on the Mac, #1737 alone grew by **8–28 buffers** after such an Apply (64: +27–28; 256: +8–12) and stayed there. Report whether the `reapply` trips here equal the `base` trips or grow by whole buffers. Do not fix anything.
- If a run records no clip or no echo, keep its folder, note it and go on.

## 7. Record placement on In 3

The smoke's check 24 (`place.py`, the pulse train recorded back on In 3):
```
& $py $env:USERPROFILE\sc-smoke\run_smoke_win.py $EXE $R\place --system ASIO --device "ASIO4ALL" --name "asio-1737-1775 place" --only 24
```
If your `--only 24` run needs 25 as well, add it (`--only 24,25`). Record the placement errors in samples over the pulses. On `main`, check 24 failed on ASIO4ALL (the input did not open). Here it must PASS: one consistent error, the same as on #1737 alone if you have that number.

## 8. Restore and verify at the end

1. Close every SoundCraft.
2. `E:\soundcraft2026\asio-host\restore.ps1`, then `verify.ps1`. Record the result.
3. Look only (Cancel, no change): Sound › Recording › 麥克風 (Model 12) › Advanced › Default Format, and the same for the playback endpoint. Both must still be **2 channels, 48000 Hz**. Record what they show.

## 9. Report back

- The steps SHA; the seven `cargo xtask ci` lines; the ASIO-feature test and clippy results; the test counts.
- The smoke table with check 25 and the device claim; the differences from the asio-1965 table.
- **The gate (step 4), first:** per run, G-RESET/G-REOPEN/G-INPUT/G-TAKE with the numbers, and the answer: can a user record on ASIO4ALL with no manual step (yes / no, and in which runs).
- Steps 5–7 with the numbers asked; step 8.
- Every `ERROR`, `panicked`, `left to the user`, `is not available; using the default` and `Stream reset was requested` line in full.

Copy `E:\soundcraft2026\results\asio-int\1737-1775\` back as `asio-1737-1775-win\`. No GitHub writes.

## Mac reference (Core Audio, RME UFX, Out 3 → In 5, this head)

Run 2026-12-01 at the code head `4768f12d`, each launch under the UFX lock, proxy env set. Folders: `~/sc-results4/asio-int/1737-1775/mac/`.

- **Smoke**: checks 1–9 PASS, 10/12 SKIP (fields not in this head), the same as #1737 alone (`e58a5b1b`, 2026-11-29). **Check 11 FAILS**, while #1737 alone passes it:
  - another app sets the UFX to 44.1k → the input's reset → one automatic reopen (input first, back at 48k);
  - that reopen changes the device rate again, and Core Audio reports it on the new input 1.1 s later as a second reset;
  - the second reset is inside the 10 s guard: `left to the user`, a WARN line the smoke counts as unknown. Play still works, but the input stays closed until Reconnect.
  - The ASIO4ALL gate looks for this same pattern: a reset after SoundCraft's own input-first reopen.
- **Check 3 (rate Apply)**: on #1737 alone, the input opened first at the new rate was reset by the rate change ("input stream error: Device sample rate changed") and stayed dead until Reconnect. Here, the same reset is answered by one automatic reopen, about 0.5 s later, and the input is live.
- **`asio_gate.py` on Core Audio** (`SC_SYSTEM=CoreAudio`, UFX, In 5), as a check of the script itself:
  - `gate`: no reset, input live, 8/8 pulses;
  - `apply3_rates`: each rate Apply → an input reset 1.4 s after the Apply → one automatic reopen → input live; take 8/8;
  - `apply3_same`: no resets, take 8/8.
- **Monitor round trip** (5 trips per pass; reported in+out 239 at 64, 623 at 256):

| Buffer | At launch, this head (3 launches) | After an identical Apply while monitoring: this head | #1737 alone, same session |
|---|---|---|---|
| 64 | 239 ×15 (+0) | 2030, 2094, 2030, 2030 (**+28–29 buffers**) | 1966, 2030, 2030, 2094 (+27–29) |
| 256 | 623 ×15 (+0) | 2670, 2414, 4718, 1902 (**+5–16 buffers**) | 2670, 2670, 2670, 3182 (+8–10) |

  The growth after an Apply that #1737 shows on its own **persists in this head** (not fixed here). At launch, the round trip equals the reported input + output exactly.
