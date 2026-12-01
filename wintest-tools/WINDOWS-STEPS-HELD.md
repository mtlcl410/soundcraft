# Windows steps: #1937 Wait for Note, held-MIDI fix (WASAPI smoke + build/ci, ASIO4ALL D1–D5; unattended)

## What changed

The D5 burst lost about 251 CCs and the note-off on ASIO4ALL. Cause: while Wait for Note waits, the audio thread holds the MIDI after the waited key in room for only 256 events (`MIDI_EVENTS`), and the pass starts a UI frame and a few callbacks later.

The fix (`59e8d817`, one commit on #1937 `bcce9333`):
- the held room is now the size of the recorded queue: `MIDI_HELD = midi::RECORDED` = 16384 events (256 KiB, allocated when the audio state is built, never on the audio thread);
- a real overflow still puts one loss mark in the take.

New test: `wait_for_note_keeps_a_burst_that_spans_callbacks_before_the_pass_starts` (note-on, 2000 CC1 over several callbacks, note-off, then PlayFromEvent). It fails on `bcce9333` (a LOST mark after 256 events) and passes on `59e8d817`. The existing `wait_for_note_marks_a_loss_when_more_comes_than_it_holds` now overfills the new room.

## The heads (TEST ONLY: fork branches; never push to them, never open a PR, post nothing to GitHub)

| Use | Fork branch | Head SHA | Made of |
|---|---|---|---|
| Build/ci + WASAPI smoke | `wintest/1937-held-steps` | (the tip of the branch: its parent is `59e8d817`) | #1937 fix `59e8d81703056f50cd10f9418e8d4b203dc240cf` + this file only |
| ASIO4ALL (A2–A4, D1–D5) | `wintest/asio-1937b` | `782a31302c9a18401f0be50f975072e15a9751fc` | the previous test head's merge `f6f9e9b5` (#1937 `bcce9333` + #1737 `e58a5b1b`), merged with `59e8d817`, + the `wintest-tools\` commit of `wintest/asio-1937` |

`wintest/asio-1937b` differs from `wintest/asio-1937` (`de2b25e4`) only by the fix: `git diff de2b25e4 fork/wintest/asio-1937b --stat` lists only `crates/playback/src/callback.rs`, `midi.rs` and `tests.rs`.

**PC, cabling, proxy, config folders, toolbar points, harness:** exactly as in `WINDOWS-STEPS-ASIO-INT.md` (fork `wintest/asio-steps`, section A and D). Do not change Windows sound settings, the Model 12 mixer or the ASIO4ALL panel. Do not unplug anything.

**Results** go to `E:\soundcraft2026\results\1937-held\`.

```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$py="$env:USERPROFILE\sc-venv\Scripts\python.exe"; $R="E:\soundcraft2026\results\1937-held"; $EXE="E:\soundcraft2026\asio-host\soundcraft.exe"
```

---

## 1. Build and tests at the PR head (Developer PowerShell)

```
git -C C:\soundcraft fetch fork wintest/1937-held-steps wintest/asio-1937b wintest/asio-1937
git -C C:\soundcraft worktree add --detach C:\sc\1937-held fork/wintest/1937-held-steps
cd C:\sc\1937-held
git log -1 --format=%H                                                        # record it; its parent must be 59e8d817
git diff --stat 59e8d81703056f50cd10f9418e8d4b203dc240cf HEAD                  # expect only wintest-tools/WINDOWS-STEPS-HELD.md
$env:CARGO_TARGET_DIR="C:\sc\1937-held-target"; cargo xtask ci                 # expect 7/7
cargo build --release -p soundcraft
cargo clippy -p soundcraft-playback --all-targets -- -D warnings
```
Targeted tests (same target dir); Mac counts in brackets:
```
cargo test -p soundcraft-playback --lib -- wait_for_note                                     # [7]
cargo test -p soundcraft-playback --lib -- wait_for_note_keeps_a_burst_that_spans_callbacks  # [1]
cargo test -p soundcraft-playback --lib -- wait loss lost                                    # [24]
```
Record the counts and the seven `ok`/`FAIL` lines. If `cargo xtask ci` fails only in `midi::tests::a_virtual_device_is_found_heard_and_followed_when_it_goes_away`, run that test alone (known flake while another MIDI sender is active) and record both. **If any build, test or clippy fails, stop and send the full output.**

## 2. WASAPI smoke at the PR head

No host-path copy, no check 25:
```
& $py $env:USERPROFILE\sc-smoke\run_smoke_win.py C:\sc\1937-held-target\release\soundcraft.exe $R\smoke-wasapi --system WASAPI --device "Model 12" --name "1937-held WASAPI"
```
Record the full PASS/FAIL table and compare it with #1937's last WASAPI table (`bcce9333`); list every check that differs.

## 3. The ASIO4ALL test head: build and tests

```
git -C C:\soundcraft worktree add --detach C:\sc\asio-1937b fork/wintest/asio-1937b
cd C:\sc\asio-1937b
git log -1 --format=%H                                                        # expect 782a31302c9a18401f0be50f975072e15a9751fc
git diff --stat de2b25e4c17e4b04a59518dc2580ee0a9a88e899 HEAD                  # expect only the three crates/playback/src files
$env:CARGO_TARGET_DIR="C:\sc\asio-1937b-target";      cargo xtask ci           # expect 7/7
$env:CARGO_TARGET_DIR="C:\sc\asio-1937b-asio-target"; cargo build --release -p soundcraft --features asio
cargo clippy -p soundcraft-playback --all-targets --features asio -- -D warnings
```
Then, in `C:\sc\asio-1937b-target`, the targeted tests of `WINDOWS-STEPS-ASIO-INT.md` A1 (#1737's own) and D (Wait for Note). Mac counts at this head: the D list's `wait loss lost` filter [25] (one more than at `de2b25e4`: the new test), `wait_for_note` [7]. Record all counts.

## 4. ASIO4ALL: host path, smoke with check 25, input gate

Exactly `WINDOWS-STEPS-ASIO-INT.md` A2, A3 and A4, with `<n>` = `1937b`:
- copy `C:\sc\asio-1937b-asio-target\release\soundcraft.exe` to `$EXE`, then `restore.ps1`, `verify.ps1`;
- smoke: `& $py $env:USERPROFILE\sc-smoke\run_smoke_win.py $EXE $R\smoke-asio --system ASIO --device "ASIO4ALL" --name "asio-1937b ASIO4ALL"`. Write "Model 12" only if **check 25 PASSES**;
- the A4 gate (input opens, "Recorded 1 clip(s)"). If it fails, the head FAILS: record the log and the reply.

## 5. ASIO4ALL: D1–D5 with your `d1937.py`

Rerun D1, D2, D3 (×3), D4 (×5) and D5 with the same `d1937.py` and the same arguments as the `asio-1937` round, against `$EXE` (now the `asio-1937b` build). Same expectations as `WINDOWS-STEPS-ASIO-INT.md` D1–D4; D3 and D4 numbers should match the `asio-1937` round (the fix does not touch placement).

**D5 is now a PASS/FAIL check** (it was INFO). Run it **3 times**, a fresh launch each. Each run sends, with no sleep: note-on 60, 2000 × CC1 (`i & 0x7F`), note-off 60; wait 1 s; Stop. Record per run:
- the burst duration (ms) and `ui.inspect.midi_events` / `midi_events_dropped`;
- the status line;
- the clip's `note_list` and the clip's CC1 count (from the saved session, as last time), and the first and last CC values;
- the app-log line `MIDI recording: input was dropped at …`, if any.

D5 PASSES when, in every run:
- the status line has **no** "MIDI input was dropped" text and the log has no `input was dropped` line;
- the clip has **all 2000 CC1**, in order (values 0..127 repeating);
- note 60 starts at tick 0 and **ends at its real note-off**: its release velocity is not the synthetic 64, and its length is about the burst duration (**about 80–90 ticks** for a 43 ms burst at 120 BPM, 960 PPQ: 1 tick ≈ 0.52 ms);
- `midi_events_dropped` is 0.

Last round on `de2b25e4` (for comparison): 1749 CC1, note length 11 with release velocity 64, "MIDI input was dropped" in the status.

After all D steps: no `ERROR` / `panicked` line in the app logs.

## 6. Report back

- Both SHAs; the seven `cargo xtask ci` lines at each head; every test count;
- the WASAPI smoke table and its differences from `bcce9333`;
- the ASIO4ALL smoke table with check 25 and the device claim; the A4 gate;
- D1–D4 PASS/FAIL with the numbers; D5 per run with the numbers above;
- every `ERROR`, `panicked`, "not available; using the default" or "Stream reset was requested" line in full.

Copy the results folder back as `1937-held-win\`. No GitHub writes.
