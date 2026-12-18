# #1939 merged-main: Windows plan (for the Windows peer, after 01:30)

Not sent to the peer; to be handed over when they are free.

## Branches (fork mtlcl410/soundcraft, new, no force)
- `wintest/1939-merged-main` = `114fa2fd1`: `a52f7c6b8` (merge of `main` f41069a70 into the PR head f5bcc3ddf) + merge of #1770's merged-main head `37cd30911` (see 1770-windows-plan.md). Same tree as `a52f7c6b8`. The PR branch `loop-record-takes` is NOT pushed.
- `wintest/1939-merged-main-with-1737` = `fe2119c42`: TEST-ONLY, `3791c3605` (a52f7c6b8 + #1737 `4667e8920`) + merge of `114fa2fd1`; same tree as `3791c3605`. Not for merging. Used only so ASIO4ALL can record (memory: ASIO4ALL must record, test head with #1737 merged).
- Order: run 1770-windows-plan.md on `wintest/1770-merged-main` first, then this plan.

## What changed vs the reviewed head f5bcc3dd
- Loop takes (`<take>-NN.wav`) are registered the way #2499 registers finished takes: placed with the transport stopped, a take of 2^23 samples or more streams from its own file; shorter ones, and any placed while the transport runs on, are in memory.
- `finish_recording` (main) now returns `PlacedRecording`; a loop take stopped before the middle of its first pass also has its recorder file removed (main's unused-take rule).
- pt-BR / zh-Hans rows dropped. Comments reworded. No change in the loop layout, numbering, preference, or Undo.

## Mac status of both heads
(`114fa2fd1` and `fe2119c42` have the same trees as `a52f7c6b8` and `3791c3605`.)
- `a52f7c6b8`: fmt, workspace Clippy `-D warnings` clean; engine 727+63+272+3, playback 147, mix 153+28+15+6, ui-egui 636 lib + 661/663 it (toolbar_keyboard_activation, toolbar_fit). Core Audio hands-on PASS.
- `3791c3605` (with #1737): fmt clean; engine 733+63+272+3, playback 203, mix all pass, ui-egui 651 lib + 663/665 it (same two). Clippy fails on `handle_transport` cognitive complexity 31/30 in `app/playback.rs`: main + #1737, a function #1939 does not touch (the #1937 with-1737 head split it). Not fixed on this test-only head; ignore for the ASIO run.

## Build / tests (wintest/1939-merged-main)
- `cargo build --release -p soundcraft`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test -p soundcraft-engine -p soundcraft-playback -p soundcraft-mix -p soundcraft-ui-egui`
  (known: toolbar_keyboard_activation, toolbar_fit, the mix cueing flake)
- New tests to name in the report: `a_long_loop_take_plays_from_its_file_once_stopped` (engine), `a_long_loop_take_streams_after_stop` (ui-egui, 2^23 samples; writes ~56 MB in %TEMP%).

## Hands-on (audio path: WASAPI on wintest/1939-merged-main, ASIO4ALL on the with-1737 head)
Mono track, loop record on, Model 12 input (silence is enough).
1. Loop 2–6 s, pre-roll 1 s, stop ~3/4 into pass 4: status "Loop-recorded 4 take(s)"; one playlist; clip `<take>-04` at 2 s; Clip List `-01..-04` (192000 ×3, ~144000); one Undo empties the track and the Clip List; Redo restores.
2. Same with Create New Playlists when Loop Recording on: 5 playlists, main one active with `-04`; Undo removes the 4 new playlists.
3. Stop 1 s into pass 1 (before its middle): nothing placed, "Loop take discarded…", and the recorder file `<take>.wav` is gone from Audio Files.
4. Long: loop 0–182 s, stop ~30 s into pass 2 (212 s): one take `-01` of 8 736 000 frames; it streams: the file `<take>-01.wav` stays open by soundcraft.exe (Resource Monitor / handle.exe), and plays back; Save writes 0 audio files. Note the private-bytes change at Stop (Mac: footprint +~150 MB at Stop, see the issue draft).
5. ASIO4ALL (with-1737 head, check 25 PASS profile): repeat 1 and 4 once; also record a 10 s plain take to confirm #1737 placement still works with the merged record.rs.

## Report back
Head SHA tested, test totals, the five steps PASS/FAIL with numbers, xruns.
