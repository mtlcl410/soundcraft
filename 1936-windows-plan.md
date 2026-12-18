# Windows plan: #1936 Count Off after merging main (s0lidr0ck review 6410746342)

Do not message the Windows peer before 01:30. Hand this over then.

## Branches (fork mtlcl410, new, no force)
- `wintest/1936-merged-main` = `924dbcfec13422e0a16ec875cedbcae854ef4a1b`: the PR branch candidate (`count-off` ee0bc4b63 + merge of main f41069a70 + 4 commits + merge of #1935's head 44c88092, comments only). The PR branch itself is NOT pushed.
- `wintest/1936-merged-main-with-1737` = `108780c9bddf1b44142e0ee587a533b66ce8c01e`: TEST ONLY, `440a8b77c` + merge of #1737 `4667e8920` (`884789dce`) + two combine-time commits + the candidate head merged in (`108780c9b`). Never for merging, nothing posted about it.

Commits on the PR candidate:
1. `98e88eddf` merge main. The count-off floor is renamed `record_floor` in `Pass`/`TakeWriter` (main has its own `floor` = `heard_from`). `placed()` now checks the heard position before main's clamp to `heard_from`: a key heard before the transport started (played in the count-off, or within the output latency after it) goes to `record_floor - 1` and is dropped, instead of being clamped onto the start and recorded. A punch during a count-off takes no heard lag.
2. `362ec166a` test `count_off_midi_is_not_recorded_at_the_start_with_an_output_latency` (fails with the naive carry-over: notes at 48000).
3. `9c71f79b1` pt-BR / zh-Hans rows dropped (English only, rule 16).
4. `e59c44feb` comments/tests in our own words, no guide pages or quotes (rule 23).
5. `440a8b77c` `transport.play {from}` moved to `play_from` (clippy complexity after the merge).
6. `924dbcfec` merge #1935 head `44c88092` (only the three comments both branches reworded; #1935's wording kept).

Combine-time commits on the with-1737 head (see `~/sc-results4/bodies-1202/combine-time-fixes.md`):
- `b919c5ec8` stamps wait for the first frame after the count-off; `Recorder::first_capture()` is shifted by the count-off skip.
- `dffba4b32` end-to-end test: a take after a 1-bar count-off is placed by device offset less record offset.

Mac at the candidate head: fmt, clippy `-D warnings`, engine/playback/mix/ui-egui tests pass (only toolbar_keyboard_activation and toolbar_fit fail, known on main); UFX Core Audio hands-on 52/52 (`~/sc-results4/pt4/1817/logs/run-924dbcfe.console.txt`). With-1737 head on the Mac: the same tests pass with the same two known failures.

## Test scope
Audio-path PR (callback MIDI placement, count-off render, take skip). Audio matrix: WASAPI on the PR candidate, ASIO4ALL on the with-1737 head (main cannot open the ASIO4ALL input without #1737). Core Audio done on the Mac.
WASAPI reports no output latency on main, so the new `placed()` path (heard position less output lag) is only really exercised on ASIO4ALL. The Model 12 must pass check 25 before claiming Model 12 on ASIO4ALL.

## A. Build + tests (PR candidate)
```
git fetch fork wintest/1936-merged-main
git switch -C t1936mm fork/wintest/1936-merged-main
git log -1 --format=%H   # 924dbcfec13422e0a16ec875cedbcae854ef4a1b
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-playback --lib -- count_off countoff counted locate_back   # 13 pass on the Mac
cargo test -p soundcraft-engine --lib -- click_countoff
cargo test -p soundcraft-ui-egui --test it -- countoff record_ready
cargo test -p soundcraft-ui-egui --lib -- count_off countoff record_again device_lost
cargo xtask ci
```
Known failures elsewhere: toolbar_keyboard_activation, toolbar_fit, the mix cueing flake (and `strip_silence_rectangles::closing_the_window_while_the_mix_window_shows_stops_the_scan` failed once under load on the Mac, passed 3/3 alone).

## B. WASAPI (Model 12), PR candidate, unattended
Fresh config, update check blocked by the dead proxy, as in the earlier rounds.
- B1 W-1..W-10 of `~/sc-results4/pt4/1817/WINDOWS-STEPS.md` (count-off display, record from stop, only-record, count-off then pre-roll, Loop Record, punch while playing, click off, 7/8 and 90 bpm, Stop/Space in the count-off, Record during a Play count-off).
- B2 click levels: capture the loopback during a 2-bar count-off at 120 bpm: 8 clicks 24 000 apart (±3), beats 1 and 5 accented (higher pitch and peak), the transport's first beat one beat after the 8th.
- B3 MIDI over loopMIDI `KB` on an instrument track, 2-bar count-off, F12 at 2.0 s: a note in bar 1 (dropped), a note pressed 0.5 s before the start and released 0.6 s after it (kept from the start, about 0.6 s long), a note 1.0 s after the start (in place). PASS: the clip has exactly the held note at tick 0 and the late note at about 1920 ticks; the bar-1 note is not in it.
- B4 the review's Locate case: record with a count-off, let it run 2 s past the start, `transport.locate` back to 0.2 s, play a note: it is written at about 0.2 s, not just before the old start.
- B5 rounds 4/5 regression: Stop and Record again during the count-off (5 points each) record nothing, no undo step, no new file.

## C. ASIO4ALL 48 kHz / 256 (with-1737 head, so the input records)
```
git fetch fork wintest/1936-merged-main-with-1737
git switch -C t1936mm1737 fork/wintest/1936-merged-main-with-1737
git log -1 --format=%H   # 108780c9bddf1b44142e0ee587a533b66ce8c01e
cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --lib -- count_off countoff counted a_take_after_a_count_off   # 16 pass on the Mac
```
Check 25 PASS (Model 12) first. In 3 is the analog loopback (SUB OUT L -> ch 3).
- C1 B1, B2, B3 on ASIO4ALL. B3 is the one that matters for the review: ASIO4ALL reports an output latency, so the held / dropped / in-place split now goes through the heard position. Record the output latency (`audio.health` or Playback Engine) and the held note's tick (expect 0) and the late note's error in ms.
- C2 MIDI in the last output latency of the count-off: send a note `L/2` after the transport starts (L = the reported output latency; poll `transport.status.countoff_left` to time it) and release it 0.3 s later. Expect: it is NOT in the clip at the start point (it was heard during the count-off), unless still held at the heard start, in which case it starts at tick 0. Record which.
- C3 NEW (combine-time item): an audio pulse take after a 1-bar count-off. Pulse file at 0 on its own track (−20 dBFS every 0.25 s from 0.1 s), Gtr mono on In 3 armed, Count Off 1 bar, Click off, `record_offset` 0. Record from 0 (Record, Play), 3 s after the count-off, Stop. Then the same pass without a count-off. PASS: both takes place the pulses at the same timeline positions within ±32 samples (the device offset is measured both times, not dropped to record-offset only: the log has no "recording placed without the device timing" warning). Repeat once with `record_offset` 100: both move by the same 100.
- C4 Record during a Play count-off (punch into the count-off): the take starts at the start point with the pulses within ±32 samples of C3's positions.
- C5 rounds 4/5: Stop and Record again during the count-off on ASIO4ALL: nothing recorded, no file.

## D. Report
`E:\soundcraft2026\results\s0-1936\<wasapi|asio>\steps.txt` + captures. Send back: heads, A counts, B/C PASS/FAIL per item, C1 output latency, C3 pulse positions with and without a count-off.

## Not here
`wintest/click-track-strip` (stacked on ee0bc4b63) does not contain this merge; it conflicts with the new head in `crates/mix/src/lib.rs`, `send_age_tests.rs`, `strip.rs` and `docs/target-app-parity.md` and needs its own re-merge before any Windows run of it.
