# Windows plan: #1669 (MIDI clock follow), test branch `wintest/1669-s0` (2026-12-22)

Head `639126893` = PR head `b7042789c` + the Song Position fix (`26f94ee7c`, `27e3d7408`, `639126893`).
Not main-merged (the PR waits for #1843, #1662, #1663). No earlier Windows plan with clock-follow hardware cases
exists for #1669 (searched plans-1219 and ~/sc-results4), so this is build + tests + the unit-level clock cases.
Private CARGO_TARGET_DIR, CARGO_BUILD_JOBS=6. No Windows sound-setting or mixer changes.

```
git fetch fork wintest/1669-s0
git switch -C t1669s0 fork/wintest/1669-s0      # 639126893
cargo fmt --all --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-ui-egui --lib --tests
cargo test -p soundcraft-playback --lib clock_follow
cargo test -p soundcraft-ui-egui --lib clock_follow
cargo test -p soundcraft-ui-egui --lib -- a_position_from_a_stopped_master a_start_from_the_master_still_ends a_position_right_after_a_stop
```
PASS = all green. Known: `playback_engine_reconnects_the_output_while_a_start_waits_for_its_first_clock` is
sleep-timed; if it fails in the full run, rerun it alone 3x and report both. Mac result at the same head:
everything passes (that test failed once under load, 3/3 alone).
