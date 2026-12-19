# Windows plan: #1936 Count Off, s0lidr0ck's second review (6421191587)

Hand over when the user says so. Do not message the Windows peer from this session.

## Branches (fork mtlcl410, no force)
- `wintest/1936-review2` = `17e38cfa46a8b01f42060a6c573020ae93558d31`: PR branch candidate. `count-off` 924dbcfec + 2 commits. The PR branch itself is NOT pushed until this plan passes.
  1. `2dd5c2ac0` `placed()` sends an entry to `record_floor - 1` only while nothing is written at or after the floor (`reach < record_floor`). A release read by a late callback no longer goes before its key at the start (review Q2).
  2. `17e38cfa4` the render clears `record_floor` when it goes round the loop. In later rounds of a counted Loop Record, a key heard just before the loop start goes to the loop start, not to `record_floor - 1` (review Q1).
- `wintest/1936-merged-main-with-1737` = `d6d2cc499` (fast-forward from `e6d3553ea`): TEST ONLY, the old with-1737 head + merge of `17e38cfa4`. The merge was clean. Never for merging, nothing posted about it.

Mac at `17e38cfa4`: fmt, workspace clippy `-D warnings`, playback/engine/ui-egui tests pass (known: toolbar_keyboard_activation, toolbar_fit). Both new tests fail on `924dbcfec` (release at 47 999 before its key at 48 016; loop key at 47 999 outside the take) and pass at the head.

## Test scope
Audio-path PR (audio-thread MIDI placement). WASAPI on the PR candidate; ASIO4ALL on the with-1737 head (main can't open the ASIO4ALL input without #1737). WASAPI reports no output latency, so `placed()`'s heard-position path only really runs on ASIO4ALL. Check 25 PASS (Model 12) first, before claiming Model 12 on ASIO4ALL.

## A. Build + tests (PR candidate)
```
git fetch fork wintest/1936-review2
git switch -C t1936r2 fork/wintest/1936-review2
git log -1 --format=%H   # 17e38cfa46a8b01f42060a6c573020ae93558d31
cargo fmt --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-playback --lib -- count_off countoff counted locate_back late_release late_key_after
cargo test -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
```
PASS: the two new tests `a_late_release_of_a_key_heard_after_the_count_off_does_not_come_before_its_key` and `a_late_key_after_a_counted_loop_record_went_round_is_in_the_take` pass, and the count-off tests are unchanged. Known failures elsewhere: toolbar_keyboard_activation, toolbar_fit, the mix cueing flake.

## B. WASAPI (Model 12), PR candidate: MIDI count-off cases
Fresh config, update check blocked by the dead proxy, as before. MIDI over loopMIDI `KB` on an instrument track, Count Off 2 bars at 120, Click on.
- B1 (as `1936-windows-plan.md` B3): F12 at 2.0 s. A note in bar 1 (dropped), a note pressed 0.5 s before the start and released 0.6 s after it (kept from tick 0, about 0.6 s long), a note 1.0 s after the start (in place). PASS: the clip has exactly the held note at tick 0 and the late note at about 1920 ticks.
- B2 key right after the start: a note pressed 20 ms after the transport rolls (poll `transport.status.countoff_left`), released 30 ms later, 5 times. PASS: every note is in the clip with note-off after note-on, at or after tick 0. None is dropped and none is zero or negative length.
- B3 Locate back (as before, B4): record with a count-off, run 2 s past the start, `transport.locate` back to 0.2 s, play a note. PASS: the note is written at about 0.2 s.
- B4 counted Loop Record, 2 bars loop, Count Off 1 bar: a note in the count-off (dropped), a note held across the start (tick 0), then in rounds 2 and 3 a note pressed 10 ms after the loop start. PASS: "Loop-recorded N take(s)"; in rounds 2 and 3 the note is at the loop start or a few ms after it, never missing.
- B5 regression: Stop and Record again during the count-off (5 points each) record nothing, no undo step, no new file.

## C. ASIO4ALL 48 kHz / 256 (with-1737 head)
```
git fetch fork wintest/1936-merged-main-with-1737
git switch -C t1936mm1737 fork/wintest/1936-merged-main-with-1737
git log -1 --format=%H   # d6d2cc49927115c849e8ee97bbc778377fd2e68a
cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --lib -- count_off countoff counted a_take_after_a_count_off millisecond_stream_clock late_release late_key_after
```
Check 25 PASS first. Record the reported output latency (`audio.health` or Playback Engine).
- C1 = B1 on ASIO4ALL (the earlier B3 case). The held note at tick 0, the bar-1 note dropped, the late note's error in ms.
- C2 MIDI in the last output latency of the count-off (as before): a note `L/2` after the transport starts (L = reported output latency), released 0.3 s later. Expected: dropped (heard in the count-off) unless still held at the heard start, then from tick 0. Record which. Then a note `L + 20 ms` after the start, released 30 ms later, 5 times (the review's Q2 shape): PASS if each note-off follows its note-on in the clip and none is lost.
- C3 counted loop record: B4 on ASIO4ALL. PASS: rounds 2 and 3 have the note at the loop start or just after it. Compare the round-1 notes with the same pass at `e6d3553ea`: they should be unchanged.
- C4 regression (from the e6d3553ea rerun): at least 5 counted pulse takes plus 5 without a count-off. PASS: every clip offset is 664 and the pulses are at +641, as before.

## D. Report
`E:\soundcraft2026\results\s0-1936-r2\<wasapi|asio>\steps.txt` + captures. Send back: heads, A counts and the two new tests, B/C PASS/FAIL per item, the C1 output latency, C2's which-case notes, C3 per-round note positions.
