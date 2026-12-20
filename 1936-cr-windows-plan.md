# Windows plan: #1936 Count Off, CodeRabbit round (2026-12-20)

TEST-ONLY branches on the fork (mtlcl410), pushed without force. The PR branch `count-off` is NOT pushed until this plan
passes and the user says so. Nothing is posted about these branches.

## Branches
- `wintest/1936-cr` = `cb171ed52` (PR candidate): #1936's head `17e38cfa4` + 5 commits.
  1. `82fb17d14` (UI) No automation writes during the count-off. Before this fix, a track in Write mode wrote its fader at
     the start position while the count-off ran, so a pass stopped during the count-off left a changed point and an undo
     step. Test: `write_automation_waits_for_the_count_off`.
  2. `e22648462` (real-time callback) Count-off detection by the frames rendered since the transport started
     (`rolled`), not the playhead. The render no longer clears `record_floor` when it goes round the loop. A loop shorter
     than the output latency goes round before the player hears the transport start. Before this fix, a key heard during
     the count-off but read after that went to the take's start. Test:
     `count_off_midi_read_after_a_short_loop_went_round_stays_before_the_start`.
  3. `813f83b71` (UI + engine requests; CodeRabbit 4990554368) A locate or restart during a RECORD count-off cancels
     the pass, as measured in batch 10 (`~/sc-results4/pt-compare/batch10-results.md`). Ruler/`transport.locate`,
     `transport.play {from}` and Play Edit (Alt+[) discard the pass like Stop does in the
     count-off: no clip, no undo step, no take file, no MIDI. Then the ruler/locate plays on from the new place, and
     Play Edit plays the selection, out of record. Rewind/Fast Forward/Return to Zero stop there. Memory
     location recall, Next/Previous Marker and Tab are now a cue (`TransportRequest::Cue`): the count-off goes on and
     the pass records from its own start. A play-only count-off is unchanged. Before this fix, a locate in the
     count-off moved the start but the take kept the old `record_start`, and a restart left the recorder's skip
     running. Tests: `a_locate_during_a_record_count_off_cancels_the_pass_and_plays_on_from_there`,
     `a_locate_during_an_audio_count_off_places_no_take_and_removes_its_file`,
     `play_from_during_a_record_count_off_cancels_the_pass_and_plays_on_from_there`,
     `play_edit_during_a_record_count_off_cancels_the_pass_and_plays_the_selection`,
     `rewind_fast_forward_return_to_zero_and_go_to_end_during_a_record_count_off_cancel_the_pass_and_stop`,
     `a_marker_recall_during_a_record_count_off_only_moves_the_selection`,
     `a_locate_during_a_play_count_off_moves_its_start_and_the_count_off_goes_on`.
  4. `c52fd1ab3` Go to End during a record count-off is treated like Return to Zero: it cancels the pass and STOPS at
     the end of the content instead of playing on. INFERRED, NOT MEASURED. Batch 10 measured RTZ/RW/FF as a stop, Go to
     End is the matching transport button, and #2454 groups it with RTZ. The test is the RW/FF/RTZ one, now
     `rewind_fast_forward_return_to_zero_and_go_to_end_during_a_record_count_off_cancel_the_pass_and_stop`.
  5. `cb171ed52` Half-Speed (Shift+Space) during a record count-off cancels the pass and STOPS. The counter stays at the
     start and nothing plays. It uses the Stop status line. This was measured in batch 10, R4 on the en-US layout. Play
     Edit still plays the selection. Test: `half_speed_during_a_record_count_off_cancels_the_pass_and_stops`. The old
     combined test is split, so Play Edit has its own test now.
- `wintest/1936-cr-with-1737` = `7bd865e84`: TEST ONLY, never for merging. It is `dd170e54b` (=
  `wintest/1936-merged-main-with-1737` `d6d2cc499` + a merge of `e22648462`), then a merge of `813f83b71` (`b2c1e7d1e`),
  then clean merges of `c52fd1ab3` (`8f2ef7269`) and `cb171ed52` (`7bd865e84`). That `813f83b71` merge
  had one conflict: the with-1737 head finishes a punch tail (`settle_take_tail`) before PlayFrom/Locate jumps. It was
  resolved by keeping that call in the new `play_on_from` and `locate` helpers.

Mac at `813f83b71` (re-run at `c52fd1ab3` and `cb171ed52`: fmt, clippy, and the engine/playback/ui-egui lib tests all pass;
ui-egui lib is 656 at `cb171ed52`): fmt and workspace clippy `-D warnings` are clean. engine lib 719, playback lib 159, ui-egui lib 655
passed; ui-egui `it` 678 passed, 2 failed (only the known toolbar_keyboard_activation and toolbar_fit); engine `it` 1
failed (`clap_e2e::rescanning_one_plugin_of_a_format_switched_off_is_refused`, which fails the same way at the base
`e22648462`). Mac at `b2c1e7d1e` (re-run at `8f2ef7269` and `7bd865e84`: fmt, clippy, and the engine/playback/ui-egui lib tests all pass; ui-egui lib is 671 at `7bd865e84`, built in a target dir of its own): fmt and workspace clippy `-D warnings` are clean; engine lib 726, playback lib 219, ui-egui lib 670 passed (the restart tests
restart tests among them); ui-egui `it` 680 passed, 2 failed (the same two known); engine `it` 272 passed.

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
git log -1 --format=%H   # cb171ed52654276ce3cbe51a1b2147a0717415e3
cargo fmt --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-playback --lib -- count_off countoff counted locate_back late_release late_key_after short_loop
cargo test -p soundcraft-ui-egui -- write_automation_waits_for_the_count_off
cargo test -p soundcraft-ui-egui --lib -- during_a_record_count_off during_an_audio_count_off during_a_play_count_off
cargo test -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
```
PASS criteria:
- The two CR tests and the 8 restart tests pass.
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

- CR3 restart during a RECORD count-off. Use the B setup plus an audio track (Model 12 In 1) record-enabled, Count Off
  2 bars, insertion at 2 s, a memory location 1 at 10 s. For each case: F12, wait about 1 s (still counting off), then
  the action. After each, check: no new clip on either track, no new file in the session's Audio Files folder, no new
  Edit > Undo entry, the Record buttons not flashing, and the status line.
  - a) click the ruler at 9 s: plays on from 9 s at once, not recording. Status "Located during the count-off: nothing
    was recorded." Repeat at 1 s (before the start).
  - b) the same with Loop Record over 2-6 s: plays from 9 s in a line (no wrap), not recording.
  - c) select 6-8 s, then Alt+[ (Play Edit): plays 6-8 s at once and stops at 8 s, not recording. Status "Restarted
    during the count-off: nothing was recorded."
  - c2) Shift+Space (half speed) during the count-off: STOPS at once, the counter stays at the start (2 s), nothing plays
    (no half-speed playback). Status "Stopped during the count-off: nothing was recorded." Measured in batch 10 (R4).
  - d) Rewind, Fast Forward, Return to Zero, Go to End (one per run): stops at once, at 1 s / 3 s / 0 / the end of the
    content (Min:Secs counter; in Bars|Beats, the bar before or after). Status "Stopped during the count-off: nothing
    was recorded." Go to End stopping is inferred from RTZ, not measured in the reference.
  - e) recall memory location 1 (Period 1 Period): the count-off goes on; recording starts at 2 s; let it record 2 s and
    press Stop. PASS: one take starting at 2 s with a single Undo "Record"; the selection was at 10 s after the recall.
  - f) a play-only count-off (Space, nothing armed): click the ruler at 9 s. PASS: the count-off goes on and the
    transport rolls from 9 s (unchanged).
  PASS: a-d record nothing (no clip, file, undo entry, or MIDI), and the transport does what each item says.

## C. ASIO4ALL 48 kHz / 256 (with-1737 head)
```
git fetch fork wintest/1936-cr-with-1737
git switch -C t1936cr1737 fork/wintest/1936-cr-with-1737
git log -1 --format=%H   # 7bd865e84caf12637e2133eeae081a90816e2ec7
cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --lib -- count_off countoff counted a_take_after_a_count_off millisecond_stream_clock late_release late_key_after short_loop
cargo test -p soundcraft-ui-egui --lib -- during_a_record_count_off during_an_audio_count_off during_a_play_count_off
```
Check 25 PASS first. Record the reported output latency L (`audio.health` or Playback Engine).
- C1-C2: B1-B5 on ASIO4ALL, plus C1/C2 of `1936-review2-windows-plan.md`, same PASS criteria.
- CR1 on ASIO4ALL. The loop must be shorter than L: at 256 frames, L is usually above 10 ms. Use the shortest loop the UI
  allows, and log its length next to L. If the loop can't be made shorter than L, raise the ASIO4ALL buffer (512 or
  1024) and log the new L.
  PASS: no take has the count-off note at the loop start.
  Compare once with `d6d2cc499`, where the note is expected at tick 0. This is the bug.
- CR2 on ASIO4ALL: same as B CR2, same PASS criteria.
- CR3 on ASIO4ALL: a, c (Play Edit), c2 (half speed), d (RTZ and Go to End) and e from B CR3, with the audio track on the Model 12 input. Same PASS
  criteria. Also check that no take file is left in Audio Files after a/c/d.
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
- CR3 a-f: PASS/FAIL, status lines, and the Audio Files listing before and after
- C3 per-round note positions
- C4 offsets and pulse positions
