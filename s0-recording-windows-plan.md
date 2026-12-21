# #2456 / #2457: s0lidr0ck 12-21 blockers (2026-12-22): Windows runs

PR branches stay at #2456 `628d1c793` and #2457 `6450da78a` (not pushed). Test only:

| Branch (fork mtlcl410, TEST ONLY) | Head | Host |
|---|---|---|
| wintest/2456-s0 | db55e6751 (628d1c793 + merge of today's `main` 443ad3e32 + the fix) | build/tests, WASAPI (structural) |
| wintest/2456-s0-with-1737 | b00b18a46 (the earlier ASIO head 1d89fafa3 = 628d1c793 + #1737 4667e8920 + window-offset commit, with the fix db55e6751 cherry-picked; no new `main`) | ASIO4ALL |
| wintest/2457-s0 | 3ae20b419 (6450da78a + merge of today's `main` 8d645d087 + the fix) | build/tests, WASAPI (structural) |
| wintest/2457-s0-with-1737 | e0c2d5a63 (the earlier ASIO head ee9cf149b = 6450da78a + #1737 4667e8920, with the fix cherry-picked; no new `main`; its `cargo fmt --check` diff in `engine/src/io/record.rs` comes from that head, not the fix) | ASIO4ALL |

`git fetch fork wintest/2456-s0 wintest/2456-s0-with-1737 wintest/2457-s0 wintest/2457-s0-with-1737`; check heads with
`git log -1 --format=%H`.

Rules as before: fresh SOUNDCRAFT_CONFIG_DIR per run, `--control 0`, no system or device-panel setting changed, private
target dir per head (delete it afterwards). JOBS: CARGO_BUILD_JOBS=4 for builds, 2 for tests; never two builds at once.
ASIO4ALL: per-exe-path host profile (p5), Model 12, loopback on In 3; level check first (check 25 PASS) or run no ASIO
case and report. Restore p5 and run c25 after ASIO. WASAPI on this rig is structural only (the WASAPI input is silent).
Record xruns, late callbacks and panics for every run.

## 1. Build and tests (plain heads)
`cargo build --release -p soundcraft`; `cargo test -p soundcraft-engine -p soundcraft-playback -p soundcraft-ui-egui
--no-fail-fast`; `cargo clippy --workspace --all-targets -- -D warnings`. Known Mac failures, not ours:
`shared_controls::toolbar_keyboard_activation_changes_tools_without_transport_or_marker_actions`,
`toolbar_fit::every_section_fits_a_1470_point_window_without_a_scroll_bar` (report if they fail or pass on Windows).
New tests: #2456 ui-egui `app::playback::tests::return_to_zero_during_a_punch_then_stop_before_the_punch_in_keeps_the_take`;
#2457 engine `edit_modes::an_earlier_held_take_keeps_its_file_in_the_clip_list_after_a_later_pass_and_undo`,
`edit_modes::a_held_take_on_a_duplicated_playlist_survives_undo_and_redo_of_the_duplicate`.
On the -with-1737 heads: the same tests (build only once, on the ASIO pass).

## 2. Cases (same shapes as the Mac script `~/sc-results4/reviews/s0-recording/mac_run.py`; src = pulses.wav at 0 to Main,
each case on a fresh mono track armed on the loop input, output none; 48 kHz)
#2456 (on wintest/2456-s0 for WASAPI, wintest/2456-s0-with-1737 for ASIO4ALL):
- R1 (x2) insertion 3 s, Pre/Post-Roll on, pre-roll 1 s; Record; at 7 s `transport.rtz`; Stop before 3 s (about 1.5 s).
  Expect: recording still on after RTZ; ONE clip from 144000 at offset 0; its file exists; status "Recorded 1 clip(s)",
  not "Stopped before the punch-in point". ASIO: pulses at 4 s and 5 s in the clip at the loop offset.
- R2 (x2) selection 3-7 s, no pre-roll; at 5 s RTZ; Stop at about 1 s. Expect one clip from 144000, file kept; ASIO pulse 4 s aligned.
- U1 insertion 3 s, pre-roll 1 s, Stop at 6 s: clip 144000-~288000 at offset 0 (the cut still applies to an unmoved pass).
- U2 selection 3-5 s with pre-roll 1 s (ends by itself): clip 144000-240000, offset 0, file = clip.
- U3 insertion 3 s, pre-roll 1 s, Stop at 2.7 s: no clip, no new take file, "Stopped before the punch-in point".
- F1 selection 3-7 s, at 5 s `transport.locate` 10 s, Stop: one clip from 144000, ending at or before 336000.
- Q1 insertion 3 s, pre-roll 1 s, `transport.record` again at 2.9 s (playback runs on), Stop after 1.5 s: no clip, no file.
- L1 loop record 1-3 s, Stop at about 6.9 s: every full round a 96000 clip from 48000 at offsets 0/96000/192000 (none shortened).
- H1 two passes at insertion 3 s with pre-roll (Stop 4.5 s, 5.5 s), then Undo, Undo, Redo, Redo: clips follow the steps.
Mac Core Audio at db55e6751: 11/11 PASS, 0 xruns, 0 late callbacks (loop offset 623 samples on this branch).

#2457 (wintest/2457-s0 WASAPI, wintest/2457-s0-with-1737 ASIO4ALL); base: a 6 s pass from 0, then `clip.edit_lock`:
- K5 two punches 2-3 s over the locked clip (each held); `edit.undo` (the lock), `edit.redo`, `edit.undo`, `track.new`,
  `edit.undo`: both take files stay in the Clip List (`session.inspect` sources) and on disk after every step; lock
  again; `transport.place_held_takes` -> `placed 1, left_out 0`, and the clip at 96000 plays the LATER take's file.
- K6 `track.playlist_duplicate`, punch 2-3 s (held), `edit.undo`, `edit.redo`, `transport.place_held_takes` ->
  `placed 1, left_out 0`, placed on the copy (shown playlist).
- K7 edges: punch from the locked clip's end for 1 s -> placed, not held; punch 0.5 s either side of its end -> held;
  place -> locked piece ends 0.5 s before the end; Undo -> the locked clip whole.
- K8 loop record 1-3 s over the locked clip: the first round held; Undo, Undo, Redo, Redo keep its file in the Clip List.
- K9 punch 2-5 s over the locked clip with RTZ at 3.5 s and Stop at 1 s: held; Undo keeps its file in the Clip List.
- Regression: the earlier K1-K4 (same as the 6450da78a runs) once each on WASAPI.
Mac Core Audio at 3ae20b419: 5/5 PASS, 0 xruns, 0 late callbacks.

## 3. Report
Results to `issues/s0-recording/windows-results.md`: per head and host, case, runs, pass, clip spans/offsets, files,
place results, xruns/late callbacks/panics. Report each head as it finishes.
