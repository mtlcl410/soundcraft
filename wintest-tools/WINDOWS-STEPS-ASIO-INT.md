# Windows steps: ASIO4ALL recording on the four #1737 test heads (unattended)

## What these heads are

Each head is one of our audio-path PRs with #1737 merged in. #1737 is "open the input before the output", head `e58a5b1b`.

- On `main`, ASIO4ALL cannot open an input. Record says "Cannot record: no audio input device". The log shows "Stream reset was requested by the ASIO driver", then "`ASIO4ALL v2` is not available; using the default".
- With #1737, Windows recorded 20/20 clicks on ASIO4ALL.
- So these heads let each PR's ASIO steps record real audio.
- Earlier rounds marked these steps "BLOCKED (known ASIO4ALL input issue)". **That is no longer an acceptable result here.** If the input still does not open on one of these heads, it is a FAIL of that head: report it with the log.

Each head is the merge commit plus one commit that only adds `wintest-tools\` (the harness files and that head's `CONFLICTS.md`: how the merge was resolved). No Rust code differs from the merge commit.

**The heads are TEST ONLY.**
- Fork branches only. Never push to them, never open a PR from them, and post nothing to GitHub about them.
- Report the results back here only.

| Test head | Fork branch | Head SHA | Made of |
|---|---|---|---|
| asio-1936 | `wintest/asio-1936` | `f4f6d285bc7ce60a52a527f113570882689bfce5` | #1936 Count Off `43564242` + #1737 `e58a5b1b` |
| asio-1937 | `wintest/asio-1937` | `de2b25e4c17e4b04a59518dc2580ee0a9a88e899` | #1937 Wait for Note `bcce9333` + #1737 `e58a5b1b` |
| asio-1963 | `wintest/asio-1963` | `1d249521702e1cda003e375536b6c2bdc394a9ba` | #1963 WASAPI Exclusive `7beb8952` + #1737 `e58a5b1b` |
| asio-1965 | `wintest/asio-1965` | `2ee0b424a27514d155cff58d462d09485eabc942` | loop-punch fix `3e9f341f` (issue #1965, on #1912) + #1737 `e58a5b1b` |

**Scope: ASIO4ALL only.** WASAPI was already run for these PRs; do not repeat it.

**PC and cabling.**
- Windows 11 with the TASCAM Model 12 over USB.
- ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256", kept for the fixed host path `E:\soundcraft2026\asio-host\soundcraft.exe`.
- **In 3 is the analog loopback** (Model 12 SUB OUT L → ch 3). On ASIO4ALL, the Model 12 inputs show as `In 1` … `In N`. Every audio-record step below records from **In 3**, so the take must hold the pulses the app played.
- Do not change Windows sound settings, the Model 12 mixer or the ASIO4ALL panel. Do not unplug anything.

**Results** go to `E:\soundcraft2026\results\asio-int\<head>\`: `steps.txt`, the harness folders, app logs, and window-only shots.

**Every app launch:**
- Use a fresh config folder.
- Keep the update check away, in the same shell:
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SOUNDCRAFT_CONFIG_DIR="E:\soundcraft2026\cfg\asio-int-<head>-<step>"
E:\soundcraft2026\asio-host\soundcraft.exe --control 0      # the port is printed as SOUNDCRAFT_CONTROL_PORT=
```
- If "Update available" still shows, click Later (`ui.click` at its button) first.
- Drive everything through the control port: engine commands (`engine.execute`), `ui.click` on the toolbar, `ui.inspect`, `transport.status` and `session.inspect`.
- Toolbar points (1600×930 window): Record (1260, 22), Play (1219, 22), Stop (1178, 22), Count Off (1338, 19), Wait for Note (1319, 38). Check them on the first `ui.screenshot`.

**Harness files.** Each test branch carries the Mac harness under `wintest-tools\`:
- `sclib.py`: the control-port client;
- `rec_procedures.py`: the pulse train and the take reader;
- `loop_punch.py`: the #1965 runs;
- `take_place.py`: the WAV reader;
- `r5_mac.py`: the Mac reference for #1936 round 5.

They are written for the Mac. Use your Windows ports from the earlier rounds where you have them; otherwise copy `wintest-tools\` to `%USERPROFILE%\sc-smoke\helpers\asio-int\`. `rec_procedures.py` reads the device from the environment:
- `SC_SYSTEM=ASIO`;
- `SC_DEV="ASIO4ALL v2"` (both sides; unset `SC_OUT_DEV` and `SC_IN_DEV`);
- `SC_IN="In 3"`.

It finds `take_place.py` in its own folder.

---

## A. For every head (in this order: asio-1965, asio-1963, asio-1936, asio-1937)

### A1. Build and tests (Developer PowerShell)
```
git -C C:\soundcraft fetch fork wintest/asio-<n>
git -C C:\soundcraft worktree add --detach C:\sc\asio-<n> fork/wintest/asio-<n>
cd C:\sc\asio-<n>
git log -1 --format=%H                                   # expect the head SHA in the table
$env:CARGO_TARGET_DIR="C:\sc\asio-<n>-target";      cargo xtask ci     # expect 7/7
$env:CARGO_TARGET_DIR="C:\sc\asio-<n>-asio-target"; cargo build --release -p soundcraft --features asio
```
- `<n>` is 1936, 1937, 1963 or 1965.
- Run the targeted tests in the first target dir (`C:\sc\asio-<n>-target`); the lists are below.
- Record the test counts and the seven `ok`/`FAIL` lines of `cargo xtask ci`.
- If the build fails, stop that head and send the full output.
- If `cargo xtask ci` fails only in `midi::tests::a_virtual_device_is_found_heard_and_followed_when_it_goes_away`, run that test alone. It is a known flake when another MIDI sender is active. Record both results.

#1737's own tests, on every head:
```
cargo test -p soundcraft-engine --lib -- a_take_that_began_before_playback_is_moved_earlier a_punch_cuts_the_moved_take a_take_may_begin_before_the_session_start loop_passes_follow_the_moved_take
cargo test -p soundcraft-playback --lib -- the_input_opens_first_only_on_the_output_device the_devices_are_not_listed_where_the_order the_output_opens_on_the_device_found_before_the_input_opened latency:: a_first_capture_latched_without input_first_monitoring_keeps_every_frame clearing_the_ring_drops a_callback_after_a_half_speed_stop a_punch_during_loop_playback_keeps_the_round a_callback_at_the_loop_end_stamps the_output_callback_notes_when
cargo test -p soundcraft-ui-egui --lib -- a_punch_keeps_recording_for_the_reported_round_trip a_punch_out_waits_for_its_tail a_new_pass_finishes_the_take_still_in_its_tail a_take_in_its_tail_is_finished without_device_timing_only the_autosaved_take_plan_carries reported_latency_uses configuration_recall_keeps_the_record_offset ui_set_refuses_a_record_offset
cargo test -p soundcraft-ui-egui --test it -- the_reported_latency_is_null the_record_offset_is_set_by_command
```
Mac counts at these heads: engine 4, playback 29, ui-egui lib 9, ui-egui `it` 2. The 1936 head has one more playback test (see C).

### A2. Fixed host path and the ASIO4ALL profile
1. Close every SoundCraft.
2. Copy `C:\sc\asio-<n>-asio-target\release\soundcraft.exe` to `E:\soundcraft2026\asio-host\soundcraft.exe`.
3. Run `restore.ps1`, then `verify.ps1`, as for the smoke runs. If verify fails, stop the ASIO steps of that head and report it.

### A3. Smoke, with check 25
```
$py="$env:USERPROFILE\sc-venv\Scripts\python.exe"; $s="$env:USERPROFILE\sc-smoke"
& $py $s\run_smoke_win.py E:\soundcraft2026\asio-host\soundcraft.exe E:\soundcraft2026\results\asio-int\<n>\smoke --system ASIO --device "ASIO4ALL" --name "asio-<n> ASIO4ALL"
```
- Record the full PASS/FAIL table.
- Write "Model 12" for ASIO4ALL only if **check 25 PASSES** in this run. Otherwise write "ASIO4ALL (device not verified)", and say which device ASIO4ALL used.
- Compare the record checks with `main`'s ASIO4ALL table. On `main` the input did not open; with #1737 in, the record checks should now pass. List every check that differs from `main`.

### A4. The input opens (gate for the steps below)
1. Fresh launch from the host path.
2. Send `ui.audio_device {"system":"ASIO","output":"ASIO4ALL v2","input":"ASIO4ALL v2","sample_rate":48000,"buffer_size":256}`.
3. Expect:
   - the reply's `device.name` is ASIO4ALL, not silent;
   - `latency.output` and `latency.input` are both numbers, not null: the input opened with the output. Only the asio-1963 head also has a top-level `input` key; there it is not null;
   - `{"method":"audio.health"}` names ASIO4ALL with `silent` false;
   - no "`ASIO4ALL v2` is not available; using the default" line and no "Stream reset was requested" line in the app log.
4. Arm one mono audio track on In 3, `transport.record` for 2 s, then Stop. Expect "Recorded 1 clip(s)".

If this gate fails, the head FAILS. Record the log and the reply, and go on to the next head. Never record it as "known issue".

---

## B. asio-1965: loop-punch fix (QuickPunch and TrackPunch with Loop Playback on)

Targeted tests (A1):
```
cargo test -p soundcraft-playback --lib -- punched_in      # Mac: 3
cargo test -p soundcraft-ui-egui --lib -- punched_in       # Mac: 4
```

**What the fix does (Pro Tools Reference Guide p. 801: Loop Playback is ignored while recording).**
- Loop Playback on, a 3–5 s selection, Play, then Record at about 3.8 s with an armed audio track, in QuickPunch or TrackPunch.
- The transport no longer goes back to 3.0 s while recording: it runs on in a line to the Stop.
- The clip runs from the punch-in to the Stop. Its pulses keep one phase on the 0.3 s grid; before the fix, the phase stepped by 200 / 100 ms at each wrap.
- The base take before and after the clip is untouched.
- In Normal mode, Record during playback does not punch audio in (#1912), and the status says "Punch Recording is off…".

Run, after A2 (one command, unattended; the harness drives the transport by command):
```
$env:LP_CMD="1"; $env:LP_EXPECT_LINE="1"
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV -ErrorAction SilentlyContinue
py $env:USERPROFILE\sc-smoke\helpers\audio_lock.py $env:USERPROFILE\sc-venv\Scripts\python C:\sc\asio-1965\wintest-tools\loop_punch.py E:\soundcraft2026\asio-host\soundcraft.exe E:\soundcraft2026\results\asio-int\1965\lp punch_quickpunch punch_trackpunch punch_normal
```
If `sclib.launch` uses an `fcntl` lock, use `audio_lock.py` as above. Your ported `loop_punch.py` from the WASAPI run is fine too.

The harness:
- writes a pulse file (a click every 0.3 s from 0.1 s; its amplitude says which source second it is from);
- records a 0–12 s base take on Gtr (In 3, Loop Playback off);
- then, per scenario, sets the punch mode, Loop Playback on, selection 3.0–5.0 s, Play, Record at about 3.8 s, about 7.4 s of recording, Stop.

Expected, from each scenario's `log.txt`:

| Check | QuickPunch / TrackPunch | Normal |
|---|---|---|
| `LP-BASE` | the base take has pulses on In 3 (if none: see below) | same |
| `LP-RECORDING` | every sample recording | 0 recording |
| `LP-WRAPS` | **PASS**: no wrap while recording | INFO: wraps, not recording |
| `LP-STATUS-STOP` | `Recorded 1 clip(s)` | "Punch Recording is off: …" |
| `LP-NEWCLIPS` | one clip from about 3.8 s, about 7.4 s long (Mac: 3.827 s + 7.456 s) | none |
| `LP-INLINE` | **PASS**: the pulse phase spread on In 3 is ≤ 2 ms and the amplitudes are non-decreasing (the clip is laid in line) | — |
| `LP-BED` | **PASS**: base take 0 → clip start, and clip end → 12.0 s, with offset = start (untouched) | base take whole, 0–12.0 s |
| `LP-BEYOND` | INFO: pulses past 5.0 s are expected now | — |

On ASIO4ALL **all** of these are judged, including `LP-PULSES` / `LP-INLINE`: In 3 has the loopback.
- If `LP-BASE` shows no pulses on In 3, find the loopback channel as smoke check 7 does: play one pulse on Main, record every `In N`, and take the first channel at ≥ −40 dBFS. Re-run with that `SC_IN` and say which channel it was.
- If the input does not open: FAIL (see A4).

Report:
- per scenario, the PASS/FAIL/INFO lines;
- the new clip (start, length);
- the phase spread in ms;
- the pulse table of the clip.

---

## C. asio-1936: Count Off (round-5 W-R5-1 and round-4 W-R4-1 on ASIO4ALL)

Targeted tests (A1):
```
cargo test -p soundcraft-ui-egui --lib -- record_again count_off stop_during_an_audio_count_off
cargo test -p soundcraft-ui-egui --test it -- countoff
cargo test -p soundcraft-playback --lib -- count_off a_counted_off_pass_is_heard
```
- Expect these to pass: `record_again_during_an_audio_count_off_records_nothing_and_plays_on`, `record_again_during_a_midi_count_off_records_nothing_and_plays_on` and `record_again_after_the_count_off_punches_out_and_places_the_take`.
- Also expect `a_counted_off_pass_is_heard_from_its_start_when_the_count_off_ends`. This head adds it: the take is timed from the end of the count-off, not from its first click.

Session setup, used by C1 and C2 (fresh launch, after A2 and A4's `ui.audio_device`):
1. Import a pulse file at 0 on a new track, so the Main output plays it into the loopback. Use `rec_procedures.write_source`: a −20 dBFS click every 0.25 s from 0.1 s, 20 s long.
2. Add a mono audio track "Gtr": input **In 3**, output none, record-enabled.
3. `options.countoff` true, `options.click` true, `options.pre_post_roll` false, `edit.select {"start":0,"end":0}`.
4. Count Off is 2 bars at 120 bpm: 4 s. Bar 2 is its last 2 s.
5. `session.save_as` `E:\soundcraft2026\asio-int\1936\<step>\s.scraft`.

Before each pass, note the undo label (`session.inspect` → `undo`) and the files in the session's `Audio Files`.

### C1. Round 5 W-R5-1: Record again during the count-off records nothing and plays on
1. Run five passes. Record again at about **1800, 1400, 1000, 600 and 200 ms** of count-off left: poll `transport.status` → `countoff_left`, in samples at 48 kHz. Each pass:
   - `ui.click` Record (Record Ready), then `ui.click` Play;
   - poll until `countoff_left` ≤ the target, then `ui.click` Record;
   - 0.15 s later, the status line reads "Punched out during the count-off: nothing was recorded.";
   - after the rest of the count-off + 1 s, `transport.status` shows `playing` true, `recording` false, `position` > 0; `ui.inspect` `record_button` is "off"; the status line still says the same;
   - `ui.click` Stop. Then: Gtr has no clip, the undo label is unchanged, no new file in `Audio Files`, and no new `.wav` under the config folder (`dir /s`).
   - If the status right after the Record click is "Recorded 1 clip(s)" or "Nothing was recorded: …", the click landed after the transport rolled: that was an ordinary punch-out. Note it INFO and repeat that point.
2. Punch-out after the count-off:
   - Record, Play; wait the count-off + 2 s; `ui.click` Record.
   - 0.8 s later: "Recorded 1 clip(s)", `playing` true, `recording` false.
   - Stop. Expect one clip on Gtr starting at 0 **with the pulses from In 3 in it** (read the take: pulses at 0.1 s + k × 0.25 s, all at one offset, the record latency), undo "Record", and one new file.
   - Record the clip start, its length, and the pulse offset in samples.

### C2. Round 4 W-R4-1: Stop during the count-off, ×5, then a full pass
1. Run five passes. `ui.click` Stop during bar 2 at about **0.2, 0.6, 1.0, 1.5 and 1.9 s into bar 2**: `countoff_left` ≈ 1.8, 1.4, 1.0, 0.5 and 0.1 s × 48000. Each pass is Record (Record Ready), Play, wait, Stop. Expect after each:
   - the status reads "Stopped during the count-off: nothing was recorded.";
   - Gtr has no clip; the undo label is unchanged; no new file in `Audio Files` and none under the config folder.
   - A Stop that lands after the counter moved ("Recorded 1 clip(s)" / "Nothing was recorded: …") is INFO: repeat that point.
2. A full pass:
   - Record, Play; let the count-off finish; record about 2 s; Stop.
   - Expect "Recorded 1 clip(s)", one clip on Gtr starting at 0, undo "Record", and one new file **with the In 3 pulses in it**.
   - Record the pulse offset (record latency) in samples.
   - It should be steady across the C1 step-2 pass and this pass, within a few samples. Say if it is not.

---

## D. asio-1937: Wait for Note (the audio-take parts, and the burst check)

**MIDI source.** The loopMIDI port **`KB`** is the script keyboard, as in the #1828 runs. In the driver's Python:
```python
import mido, time
kb = mido.open_output([n for n in mido.get_output_names() if n.startswith("KB")][0])
def send(*b): kb.send(mido.Message.from_bytes(list(b))); return time.monotonic()
```
Wait until `ui.inspect.midi_inputs` lists `KB` with `open: true` (the app rescans every 2 s). Notes go to an instrument track with input `MIDI:*:KB` (use the exact name from `midi_inputs`).

Targeted tests (A1):
```
cargo test -p soundcraft-playback --lib -- wait loss lost                                  # this head on the Mac: 24 (#1937's 23 + #1737's a_lost_stream test)
cargo test -p soundcraft-playback --lib -- wait_for_note_keeps_a_loss_that_follows         # 1
cargo test -p soundcraft-ui-egui --test it -- wait_for_note record_ready
cargo test -p soundcraft-ui-egui --lib -- the_autosave_keeps a_loop_pass_started_by_a_note a_pass_started_by_a_note record_ready
```

What this head adds over #1937 alone, so the placement is right with #1737:
- a pass that a note starts is stamped where its playhead started;
- a Loop Record pass that a note starts is timed at the loop start plus its lead silence.

D3 and D4 check exactly this, on real audio.

All the steps below:
- run after A2, with A4's `ui.audio_device` call;
- use the pulse file at 0 on its own track (as in C), playing out through the loopback;
- use an audio track "Gtr", mono, input **In 3**, output none.

### D1. Round-3 W11: the autosaved start equals the audio start
1. Fresh launch; do not save the session. Arm Gtr and an instrument track (input `KB`). `options.wait_for_note {"value": true}`.
2. `ui.click` Record → `transport.status` shows `record_ready` true, `waiting_for_note` true.
3. `send(0x90,60,100)`, 0.2 s later `send(0x80,60,0)`.
4. After 2 s, open `%SOUNDCRAFT_CONFIG_DIR%\Autosave\*\recording.json` and note its `start`.
5. 2 s later, Stop.
6. Expect:
   - the Gtr clip start (`session.inspect`) **equals** that `start`, and is > 0 (Mac: 340, Windows WASAPI round 3: 48298 with a later start point);
   - the Gtr take **holds the In 3 pulses**;
   - the MIDI clip starts at the start point with its note at tick 0.
7. Record both starts and the take's first pulse position.

### D2. #1828 W-12 and W-13: audio-only, and audio + MIDI
- **W-12, audio only.**
  - Arm only Gtr; Wait for Note on. `ui.click` Record.
  - Expect Record Ready, `waiting_for_note` false, and the status "Record Ready: Wait for Note waits only for MIDI …".
  - `ui.click` Play, record 1.5 s, Stop. Expect "Recorded 1 clip(s)" and a Gtr take with the In 3 pulses.
- **W-13, audio + MIDI.** Run it in a fresh app.
  - `edit.select {"start": 480000, "end": 480000}`; arm Gtr and a new instrument track. `ui.click` Record.
  - Expect waiting, with `transport.status.position` = 480000.
  - Log `ui.inspect` (`status`, `midi_inputs`, `midi_events`). Send one note, then log `transport.status` and `midi_events` again. Wait 1.5 s, Stop.
  - Log the status line and the app-log lines "Record Ready on/off (…)".
  - Expect:
    - the MIDI clip starts at 480000 with its first note at tick 0;
    - the audio clip starts within 480000..482400 (within 50 ms after it);
    - the audio clip holds the In 3 pulses.
  - Log both starts.

### D3. Round-3 W15 on ASIO4ALL: Loop Record pass started by a note, pulse alignment
1. Arm Gtr and an instrument track (`KB`). Options › Loop Record on, pre/post-roll off, `edit.select {"start":96000,"end":192000}` (2–4 s).
2. (a) Wait for Note off. `ui.click` Record, then `ui.click` Play. Let it run 3 passes and part of a 4th, then Stop.
   - For every Gtr pass (every playlist), note each pulse's position minus the loop start, minus (4800 + k × 12000). That is the loop latency.
3. (b) Wait for Note on. `ui.click` Record, then `send` a note. Run the same 3+ passes, Stop, and take the same numbers.
4. Expect:
   - in (b), every pulse of every pass gives **the same number as (a)**, within a few samples (Mac: 622 in both, exactly);
   - in (b), the first pass's clip starts at the loop start, with silence before the first input.
5. Repeat (a)/(b) twice more. Record the numbers per run and the buffer size from `ui.audio_device` (`buffer_running`).

### D4. Round-3 W16 on ASIO4ALL: linear pass started by a note, pulse alignment
1. Same setup as D3, but Loop Record off, pre/post-roll off, `edit.select {"start":0,"end":0}`.
2. (a) Wait for Note off: Record, Play, record about 4 s, Stop. For each Gtr pulse, note its timeline position minus its source time (4800 + k × 12000).
3. (b) Wait for Note on: Record, send a note, record the same length, Stop. Take the same numbers. The clip starts a little after 0.
4. Expect (b) = (a), within a few samples (Mac, buffer 256: 622 in both).
5. Run (a)/(b) 5 times at buffer 256.

### D5. Round-4 W-R4-3: the burst right after the waited key (INFO)
1. A new instrument track, armed, input `KB`. Wait for Note on. `ui.click` Record.
2. From the script, at once with no sleep: `send(0x90, 60, 100)`, then 2000 × `send(0xB0, 1, i & 0x7F)`, then `send(0x80, 60, 0)`.
3. Wait 1 s, Stop.
4. Record:
   - the status line: does it add "(MIDI input was dropped during the take …)"?
   - the clip's `note_list`: note 60 should start at tick 0. If input was dropped, its length ends where the loss is, not at the note-off.
5. loopMIDI may slow the sender enough that nothing is dropped. Then the status has no "dropped" text and the note ends at its note-off: record that as INFO. The unit test covers the exact race.

After all D steps: `ui.inspect.midi_events_dropped` (0 except after D5), and no `ERROR`/`panicked` in the app log.

---

## E. asio-1963: WASAPI Exclusive head, ASIO selected with `wasapi_mode` exclusive

Targeted tests (A1):
```
cargo test -p soundcraft-wasapi-host                                  # 29 (24 library + 5 example); playback filter: 2
cargo test -p soundcraft-playback --lib -- exclusive_mode_opens_only a_wasapi_pass
```

### E1. The mode is ignored on ASIO, and a 2-track record really records
1. Fresh launch from the host path (after A2).
2. Send `ui.audio_device {"system":"ASIO","output":"ASIO4ALL v2","input":"ASIO4ALL v2","sample_rate":48000,"buffer_size":256,"wasapi_mode":"exclusive"}`.
3. Expect:
   - `device.wasapi_mode` null, `device.open_error` null;
   - no `WASAPI exclusive: …` line in the log; no "is not available; using the default" line;
   - `input` present, with `wasapi_mode` null; `latency.input` is a number.
4. `session.new` at 48 kHz. Import the pulse file at 0 on a track that plays to Main, so the loopback carries it.
5. Add two mono audio tracks, "A" on **In 3** and "B" on In 1. Arm both and `transport.record` for 5 s, then Stop.
6. Expect:
   - the status reads "Recorded 2 clip(s)";
   - `session.inspect` shows 2 clips of equal length, about 5 s;
   - **A's take has the In 3 pulses**, at one steady offset; B has noise or silence (info only);
   - `audio.health` (`{"method":"audio.health"}`): `input.skipped_passes` 0, `health.xruns` (a number), and `input.callbacks`/`input.frames` growing.
7. Play the session from 0 for 3 s: the position advances by about 3 s.
8. Record the reply, the log's open lines, the take peaks, and `audio.health`.

---

## F. Report back

For each head:
- the SHA; the seven `cargo xtask ci` lines; the test counts;
- the smoke table with check 25, and the device claim;
- the A4 gate;
- that head's steps, PASS/FAIL with the numbers asked above;
- every `ERROR`, `panicked`, "not available; using the default" or "Stream reset was requested" line in full.

Copy the results folder back as `asio-int-win\`. No GitHub writes.
