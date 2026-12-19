# Windows plan: #1735 after merging main (2026-12-19)

Hand this to the Windows peer when the user queues it (not sent from this task).
MintTee asked for `main` to be merged (review 2026-12-19, at `a69caf2b`); #1736 waits on this one.

## Branch (fork mtlcl410; the PR branch `work/g01-latency-report` is NOT pushed)
- `wintest/1735-merged-main` = `1cf1392bfff7e5940b88de4ea63794e58314a665`: the PR branch candidate.
  `a69caf2bd` + merge of main `f37a63b8e` (merge, not rebase).
- Conflicts: only `docs/gaps.md` and `docs/hardware-parity.md` (headers + log rows; both sides kept). Code merged
  cleanly. Rule 16: the pt-BR and zh-Hans catalogs are main's (this PR's latency strings show in English);
  `reported_latency_uses_the_language_decimal_separator` now expects "6,8 ms (326 samples)" in pt-BR.
- Nothing under `crates/playback` changed in the merge beyond what main brought.

## Test scope
Audio-path PR: WASAPI + ASIO4ALL at the final head; Core Audio done on the Mac.

## A. Build + tests
```
git fetch fork wintest/1735-merged-main
git switch -C t1735mm fork/wintest/1735-merged-main
git log -1 --format=%H        # 1cf1392bf...
cargo fmt --all --check
cargo build --release -p soundcraft --features asio
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
cargo test -p soundcraft-playback -- latency report_of wasapi
cargo test -p soundcraft-ui-egui -- latency reported_latency
```
Use a private `CARGO_TARGET_DIR`. Known failures elsewhere: toolbar_keyboard_activation, toolbar_fit; AU-only
plugin flakes are Mac-only. Any other failure: check it on plain main `f37a63b8e` before reporting it as ours.

## B. WASAPI smoke (Model 12, shared, device chosen by name)
1. Launch the release build with `--control 0`; sign in with the control token.
2. Buffer 64, then 256: `setup.playback_engine` and `ui.audio_device` -> `latency.output` is `null`
   (main's #1994 rule: WASAPI's output report is not taken); the row reads "output not reported · input not open".
3. Arm a track (input opens): `latency.input` about 481-487 samples (10.0 ms) at both buffers, as at `53c27645`;
   row, both commands agree. A 10 s poll: smooth drift only, no residual or backlog-packet values.
4. The Playback Engine reply carries both `latency` and `buffer_note` keys.
5. No new audio WARN/ERROR in the log.

## C. ASIO4ALL (Model 12)
1. Plain `wintest/1735-merged-main` (no #1737): buffer 256 -> `latency.output` 332 samples (6.9 ms) in the row and
   both commands, as at `53c27645`. If the input does not open (ASIO4ALL needs #1737 to open it), record that the
   readout works output-only on plain #1735 and the input reads "not open"/"not reported"; that is expected, not a
   failure of this PR.
2. If time allows, merge #1737's head locally (TEST ONLY, never pushed for merging) and arm a track: expect
   output 332 / input 332 samples at buffer 256 on our rig; row and both commands agree.
3. Buffer 64: the known open-reset (#2025 recovers from it) may leave the input unavailable; note it, not a blocker.

## Report back
Head, the test counts and any failures (with the main comparison), WASAPI input figures at 64/256, ASIO4ALL output
(and input if #1737 was merged), and whether `buffer_note` is present. Then the user pushes the PR branch.
