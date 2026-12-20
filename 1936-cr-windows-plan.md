# Windows plan: #1936 Count Off, CodeRabbit round (2026-12-20)

TEST-ONLY branches on the fork (mtlcl410), pushed without force. The PR branch `count-off` is NOT pushed until this plan
passes and the user says so. Nothing is posted about these branches.

## Branches
- `wintest/1936-cr` = `e22648462` (PR candidate): #1936's head `17e38cfa4` + 2 commits.
  1. `82fb17d14` (UI) No automation writes during the count-off. Before this fix, a track in Write mode wrote its fader at
     the start position while the count-off ran, so a pass stopped during the count-off left a changed point and an undo
     step. Test: `write_automation_waits_for_the_count_off`.
  2. `e22648462` (real-time callback) Count-off detection by the frames rendered since the transport started
     (`rolled`), not the playhead. The render no longer clears `record_floor` when it goes round the loop. A loop shorter
     than the output latency goes round before the player hears the transport start. Before this fix, a key heard during
     the count-off but read after that went to the take's start. Test:
     `count_off_midi_read_after_a_short_loop_went_round_stays_before_the_start`.
- `wintest/1936-cr-with-1737` = `dd170e54b`: TEST ONLY, never for merging. It is `wintest/1936-merged-main-with-1737`
  `d6d2cc499` plus a merge of `wintest/1936-cr`. The merge was clean.

Mac at `dd170e54b`: fmt and workspace clippy `-D warnings` are clean. playback lib: 663 passed. ui-egui: lib 219 passed;
`it` 680 passed, 2 failed (only the known toolbar_keyboard_activation and toolbar_fit).

## Test scope
This is an audio-path PR: MIDI placement on the audio thread, plus the UI automation write. WASAPI runs on the PR
candidate. ASIO4ALL runs on the with-1737 head, because main can't open the ASIO4ALL input without #1737. WASAPI reports
no output latency, so the heard-position path (and CR1's short-loop case) only really runs on ASIO4ALL. Run check 25
(Model 12) and get a PASS before claiming Model 12 on ASIO4ALL. Rules as before: fresh `SOUNDCRAFT_CONFIG_DIR`,
`--control 0`, no system setting changed, and a private target dir (delete it afterwards).

## A. Build + tests (PR candidate)
```
git fetch fork wintest/1936-cr
git switch -C t1936cr fork/wintest/1936-cr
git log -1 --format=%H   # e226484621d0159b6634ace70f2cbba479d7f108
cargo fmt --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-playback --lib -- count_off countoff counted locate_back late_release late_key_after short_loop
cargo test -p soundcraft-ui-egui -- write_automation_waits_for_the_count_off
cargo test -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
```
PASS criteria:
- The two new tests pass.
- The review-2 tests still pass: `a_late_release_of_a_key_heard_after_the_count_off_does_not_come_before_its_key` and
  `a_late_key_after_a_counted_loop_record_went_round_is_in_the_take`.
- The other count-off tests are unchanged.

Known failures elsewhere: toolbar_keyboard_activation, toolbar_fit, the mix cueing flake.

## B. WASAPI (Model 12), PR candidate
Use the setup of `1936-review2-windows-plan.md` B: MIDI over loopMIDI `KB` on an instrument track, Count Off 2 bars at
120, Click on.
- B1-B5: exactly as in `1936-review2-windows-plan.md`, same PASS criteria. These are regressions for the review-2 fixes.
- CR1 short loop, key during the count-off. Set a Loop Record selection shorter than the reported output latency: use
  the shortest the UI allows (for example 1/64 note at 300 BPM), or 50 ms if no latency is reported. Count Off 1 bar.
  Press a note during the count-off's last beat and release it before the transport starts. Run 3 times.
  PASS: none of the takes has that note at the loop start (tick 0). It is dropped as a count-off note.
  Also: a note pressed 0.5 s into the run (after the start) is recorded in a round.
  WASAPI reports no output latency, so record this as a regression check only. ASIO4ALL (C) is where the fix really
  shows.
- CR2 automation during the count-off. Put an audio track in Write mode with a fader point at 0 dB at the start
  position. Count Off 2 bars. Press Play (not Record), move the fader during the count-off, then press Stop before the
  count-off ends. Run 3 times.
  PASS: the fader automation is unchanged (no new or moved point), and Edit > Undo offers no automation step from the
  pass.
  Then do one pass that runs past the count-off and moves the fader 1 s after the start.
  PASS: points are written from the start on, and none before it.

## C. ASIO4ALL 48 kHz / 256 (with-1737 head)
```
git fetch fork wintest/1936-cr-with-1737
git switch -C t1936cr1737 fork/wintest/1936-cr-with-1737
git log -1 --format=%H   # dd170e54b585ba112a2b578f8ea4891cf7390854
cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --lib -- count_off countoff counted a_take_after_a_count_off millisecond_stream_clock late_release late_key_after short_loop
```
Check 25 PASS first. Record the reported output latency L (`audio.health` or Playback Engine).
- C1-C2: B1-B5 on ASIO4ALL, plus C1/C2 of `1936-review2-windows-plan.md`, same PASS criteria.
- CR1 on ASIO4ALL. The loop must be shorter than L: at 256 frames, L is usually above 10 ms. Use the shortest loop the UI
  allows, and log its length next to L. If the loop can't be made shorter than L, raise the ASIO4ALL buffer (512 or
  1024) and log the new L.
  PASS: no take has the count-off note at the loop start.
  Compare once with `d6d2cc499`, where the note is expected at tick 0. This is the bug.
- CR2 on ASIO4ALL: same as B CR2, same PASS criteria.
- C3 counted loop record: B4 on ASIO4ALL.
  PASS: rounds 2 and 3 have the note at the loop start or just after it, as at `d6d2cc499`.
- C4 pulse placement after a count-off: at least 5 counted pulse takes plus 5 without a count-off.
  PASS: every clip offset is 664 and the pulses are at +641, as at `e6d3553ea`/`d6d2cc499`.

## D. Report
Write `E:\soundcraft2026\results\s0-1936-cr\<wasapi|asio>\steps.txt` plus captures. Send back:
- the heads
- A: test counts and the two new tests
- B/C: PASS/FAIL per item
- L, and the CR1 loop length against L
- CR1 per-take note positions, with the `d6d2cc499` comparison
- CR2 automation points and undo list
- C3 per-round note positions
- C4 offsets and pulse positions
