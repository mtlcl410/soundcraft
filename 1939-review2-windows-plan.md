# #1770 / #1939 review 2: Windows plan (for the Windows peer; not sent)

s0lidr0ck's second #1939 review (6421191464) and three CodeRabbit threads. Audio path (record start), so Windows runs before the PR branches are pushed.

## Branches (fork mtlcl410/soundcraft, new, no force)
- `wintest/1770-review2` = `a98bfb15e`: #1770 head `0dcb4b610` + one commit. The PR branch `fix/loop-record-passes` is NOT pushed.
- `wintest/1939-review2` = `a098960ad` (was `82814a266`, fast-forward): #1939 head `0d9d086cd` + merge of `a98bfb15e` (`d884c592b`) + `82814a266` + `a098960ad` (review 3, Create New Playlists). The PR branch `loop-record-takes` is NOT pushed.
- `wintest/1939-review2-with-1737` = `0af5694c1` (was `072e52d35`, fast-forward: + merge of `a098960ad`, conflicts in `io/record.rs`: `placement_offset` in `place_recording` and the loop test helper), TEST-ONLY: `fe2119c42` (the earlier with-#1737 test head) + merge of `82814a266` (conflicts: #1737's `shift` argument and `placement_offset` field added to the new code and tests). Not for merging; only so ASIO4ALL can record (needs #1737). Clippy on this head still fails on `handle_transport` complexity (main + #1737, not ours); ignore it there.
- Order: #1770 first, then #1939, then the with-1737 head on ASIO4ALL.

## What changed
- #1770 `a98bfb15e`: Loop Record now sends the loop to the player as its punch range (`p.set_punch`), so during the pre-roll a record-enabled track plays its clips instead of going silent (or playing its input with monitoring on). The start of a pass after the inputs are armed is a function of its own (`begin_recording`) so a test can start one without an input device.
- #1939 `82814a266`:
  - Status line after a loop take: "Loop-recorded N take(s)" counts passes (one per pass, the most any track placed), not new sources / tracks. If a track's take file can't be read while another track placed, it adds "; a recorded file could not be read, so a take is missing or ends early (<error>)". If a take can't be written to disk, it adds "; a take could not be written to disk and is kept in memory until the session is saved (<error>)".
  - A take file that can't be decoded ends the take there and the passes are worked out again from the decoded length (midpoint rule), so no short partial take is placed.
- #1939 `a098960ad` (review 3, after a hands-on comparison with an established DAW): with Create New Playlists when Loop Recording ON, new playlists are made only for passes 1..N-1; the last take lives on the main playlist (active). The new playlists are an undo step of their own ("New Playlists"), then "Record": Undo #1 removes only the new playlists, Undo #2 empties the track and the Clip List. OFF: one step, unchanged.

## Mac status
- `a98bfb15e`: fmt, workspace Clippy clean; engine 721+63+272+3, playback 147, mix 153+28+15+6, ui-egui 634 lib + 661/663 it (toolbar_keyboard_activation, toolbar_fit).
- `82814a266`: fmt, Clippy clean; engine 730+63+272+3, playback 147, mix same, ui-egui 638 lib + 661/663 it (same two).
- `a098960ad`: fmt, workspace Clippy clean; engine 730+63+272+3, playback 147, mix same, ui-egui 638 lib + 661/663 it (same two). Core Audio / UFX (In 6, loop 2–6 s, 1 s pre-roll, stop 30 % into pass 4): ON "Loop-recorded 3 take(s)", 3 playlists (Mic + 2), Mic active with `Mic_01-03`; Undo #1 "New Playlists" → 1 playlist, `Mic_01-03` still on it, 3 takes in the Clip List; Undo #2 "Record" → empty; Redo ×2 restores each step. OFF: 1 playlist, one undo step. 0 xruns.
- `0af5694c1`: fmt clean; engine 736+63+272+3, playback 203, mix same, ui-egui 653 lib + 663/665 it (same two).
- `072e52d35`: fmt clean; engine 736+63+272+3, playback 203, mix same, ui-egui 653 lib + 663/665 it (same two). Clippy: only the known `handle_transport` complexity 31/30 (main + #1737).
- Core Audio / UFX hands-on: pre-roll armed 4/4 pulses at +622 on both new heads (0/4 on `0d9d086cd`); L1–L3 at `a98bfb15e` (discarded + file removed; 1, 0.556; 1, 1, 0.721; +622; pre-roll once); S1/S4 at `82814a266` (4 takes, 1 playlist, Undo/Redo; 182 s take 8 736 000 streams, 0 files written).

## Build / tests (each of the two review2 heads)
- `cargo build --release -p soundcraft`
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test -p soundcraft-engine -p soundcraft-playback -p soundcraft-mix -p soundcraft-ui-egui` (known: toolbar_keyboard_activation, toolbar_fit, the mix cueing flake)
- New tests to name in the report:
  - ui-egui (both heads): `an_armed_track_plays_its_clip_through_the_loop_record_pre_roll` (opens the default output device or the silent clock; it plays a -60 dBFS DC clip for about 0.5 s).
  - #1939 only: engine `earlier_loop_takes_are_also_copied_to_new_playlists_when_asked` (review 3; renamed from `loop_takes_are_also_copied_to_new_playlists_when_asked`), ui-egui `loop_record_follows_the_new_playlists_preference` (updated: 3 playlists, two undo steps); engine `a_loop_pass_cut_short_by_an_unreadable_file_keeps_the_middle_rule`, `a_loop_recording_counts_its_takes_by_pass`; ui-egui `a_loop_recording_reports_a_failed_track_and_an_unwritten_take`. The write-failure tests (`a_loop_take_that_cannot_be_written_is_reported_as_a_write_error` and the second half of the app test) are Unix-only (read-only folder by permissions) and do not run on Windows.

## Hands-on (WASAPI on the review2 heads; ASIO4ALL on the with-1737 head, check 25 PASS profile)
Model 12 loopback: a pulse/tone source track playing to Main and returned to the recording input, as in the earlier #1770 runs. Loop Record on, pre/post-roll on, pre-roll 1 s, selection 2–4 s.
1. **Pre-roll on an armed track (new, #1770 head and #1939 head):** record-enable the source track (its input can be anything; Input monitoring off) and a second mono track "cap" that records the loopback. Stop ~55 % into pass 2. Expected: cap's take holds the source's pulses in the pre-roll (1–2 s of the timeline, the first second of the take file), and none in the passes (inside the loop the armed source plays its input: nothing). On the old head (`0dcb4b610` / `0d9d086cd`) the pre-roll is silent. Mac: 4/4 pulses at +622 (old head 0/4).
2. **#1770 L1–L3 (#1770 head):** stop 30 % of pass 1 (discarded, file removed), 55 % of pass 2 (1, ~0.55), 70 % of pass 3 (1, 1, ~0.7); pre-roll once.
3. **#1939 S1 (#1939 head):** loop 2–6 s, stop ~3/4 into pass 4: "Loop-recorded 4 take(s)", one playlist, `-01..-04`, Undo/Redo.
3b. **#1939 S2, Create New Playlists ON (review 3; WASAPI on `a098960ad`, ASIO4ALL on `0af5694c1`):** Setup › Preferences › Operation › "Create New Playlists when Loop Recording" on. Loop 2–6 s, 1 s pre-roll, stop ~30 % into pass 4 (dropped). Expected: "Loop-recorded 3 take(s)"; the track has the main playlist plus 2 new ones (`<track>.02`, `.03` holding `-01`, `-02`), the main playlist active with `-03`; the Edit menu reads "Undo New Playlists": Undo #1 leaves 1 playlist, `-03` still on it, `-01..-03` in the Clip List; the menu then reads "Undo Record": Undo #2 empties the track and the Clip List; Redo, Redo brings back each step (1 playlist, then 3). Then once with the preference OFF: 1 playlist, one Undo ("Record") empties it.
4. **#1939 S4 (#1939 head):** loop 0–182 s, stop ~30 s into pass 2: one take of 8 736 000 samples that plays from its file after Stop; Save writes 0 audio files.
5. **Status with a failed track (#1939 head, optional):** two armed mono tracks; after Stop the status reads "Loop-recorded N take(s)" with the right N (= passes). A failed read can't be forced by hand; the app test covers it.
6. **ASIO4ALL (with-1737 head):** repeat 1, 3 and 3b once; record a 10 s plain pulse take to confirm #1737 placement (+641 on this rig).

## Report back
Head SHAs, test totals (and the new tests by name), steps 1–6 PASS/FAIL with numbers, xruns.
