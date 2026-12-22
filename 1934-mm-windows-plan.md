# Windows plan: #1934 (Cancel Record Take) with main merged (2026-12-22)

## Branches (fork mtlcl410; the PR branch `cancel-record-take` is NOT pushed)
- `wintest/1934-mm` = `d45494e2f`: the PR branch candidate. #1934 head `be18c7523` + merge of main `e4bd4a8e9`
  (`34ce396b9`: `CancelTake` next to main's `locate_transport`/`ReturnToZero`, both test sets, catalogs = main's)
  + comment/doc-only `6698bb9c1`, `d45494e2f`. Test-only head `wintest/1934-mm-with-c0` = `794b45dd2`.
- `wintest/1934-mm-with-c0`: TEST ONLY, never for merging. `wintest/1934-mm` + `wintest/c0-1736-1737-main`
  (`55dde7292`, #1736 + main + #1737), plus test-literal fixes (`placement_offset: 0` in the cancel tests'
  plan, `heard` in main's new playback test literal). ASIO4ALL recording needs #1737's input-first open.
- Both branches are local on the Mac; push them to the fork first (user OK).

## Test scope
Audio-path PR (record pass end): WASAPI on `wintest/1934-mm`, ASIO4ALL on `wintest/1934-mm-with-c0`.
Private `CARGO_TARGET_DIR` per head, CARGO_BUILD_JOBS=6. No Windows sound-setting or mixer changes.

## A. Build + tests (each head)
```
git fetch fork wintest/1934-mm wintest/1934-mm-with-c0
git switch -C t1934mm fork/wintest/1934-mm
cargo fmt --all --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-engine -p soundcraft-ui-egui
cargo test -p soundcraft-ui-egui --lib -- cmd_period cancelled_take
cargo test -p soundcraft-ui-egui --test it -- cmd_period
```
Known on main too: `toolbar_fit::every_section_fits_a_1470_point_window_without_a_scroll_bar`,
`shared_controls::toolbar_keyboard_activation_changes_tools_without_transport_or_marker_actions` (Mac; note if
they pass on Windows).

## B. Hands-on (TASCAM Model 12; WASAPI on 1934-mm, ASIO4ALL on 1934-mm-with-c0), control port
For each system: one mono audio track armed, input = the loop input.
1. Record 3 s from stop, `ui.key {"key":".","ctrl":true}`: transport stops; no clip; the take folder has no new
   WAV (list before/after); `engine.undo_history` length unchanged; status "Record take cancelled: nothing was
   kept".
2. Loop record (selection 2 s, 2.5 passes), Ctrl+.: no clip on any playlist, no playlist added, no files, status
   "Loop record cancelled: every take of the pass was discarded".
3. Destructive Record on, record, Ctrl+.: the take goes on; status "Cannot cancel the take while Destructive
   Record is on"; then Stop keeps it.
4. Playing without recording, Ctrl+.: stops like Stop.
5. Normal take + Stop afterwards: placed as before (no regression), and Record works again after a cancel.
6. Media Folder set (main's feature): record, Ctrl+.: nothing left in the Media Folder (temporary name included).
PASS = all six on both systems. Record per case: files before/after, undo length, status text.
