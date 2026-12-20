# Windows plan: #1736 punch-out crop fix (2026-12-20)

## Branches (fork mtlcl410; the PR branch `work/g01-record-placement` is NOT pushed)
- `wintest/1736-cr2` = `4ecea751a`: the PR branch candidate, a fast-forward of `wintest/1736-cr` (`200b02d18`).
  `4ecea751a` ends the punch range at a punch-out or Stop inside it (CodeRabbit 4989530639): a take placed later
  than the one the tail is sized for (a positive record offset, or a compensation that grew during the pass) ran
  past the punch-out and the range (the selection) kept that part over what the track held there. A pass the
  transport jumped in (PlayFrom / Locate while recording) keeps the selection's range. UI thread only; the
  playback callback is unchanged.
- `wintest/1736-cr2-with-1737` = `d6b7789ec`: TEST ONLY, never for merging. `wintest/1736-cr-with-1737`
  (`361103553`) + a merge of `4ecea751a` (clean). ASIO4ALL recording needs #1737's input-first open. fmt, workspace
  clippy -D warnings and the ui-egui/engine lib tests passed on macOS.

## Test scope
Audio-path PR: WASAPI + ASIO4ALL at these heads (Core Audio on the Mac). Placement is unchanged from `200b02d18`;
rerun the punch cases of `1736-cr-windows-plan.md` (B3, B4, C3) and the new crop case below.

## A. Build + tests (`wintest/1736-cr2`)
```
git fetch fork wintest/1736-cr2 wintest/1736-cr2-with-1737
git switch -C t1736cr2 fork/wintest/1736-cr2
git log -1 --format=%H        # 4ecea751a...
cargo fmt --all --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
cargo test -p soundcraft-ui-egui --lib -- punch_out punch_tail tail quit record_offset
```
`a_punch_out_inside_the_punch_range_ends_the_take_there` and `a_punch_out_after_a_jump_keeps_the_punch_range`
must pass. Known failures and flakes as in `1736-cr-windows-plan.md` A. Use a private `CARGO_TARGET_DIR` per head.

## B. WASAPI (TASCAM Model 12, shared, 48 kHz / 480), `wintest/1736-cr2`
Structural (the WASAPI input is silent): read clip `start`, `length` and source `offset`. Script
`~/sc-results4/hw-loop/pdc-1736mm/run.py` (device = Model 12 WASAPI, ignore the pulse analysis).

B3, B4: rerun exactly as in `1736-cr-windows-plan.md` (punch at record offset -480 with 2 Maximizers: start
48000, length 48000, source offset 622; Quit through the control port inside a 1 s tail keeps the take, recovered
on relaunch, x3). Both must match the `200b02d18` results.

B6 (new, the crop). No inserts, compensation on, pre-roll off (record_start = 48000), post-roll on, playback past
the punch, punch 1-2 s (48000-96000). Existing material first: a plain ~4.3 s pass on `cap` from 0 at record
offset 0; note its clip (start 0, length L0, source offset O0). Then record offset +480 and the punch pass over it.
S = the position `transport.status` returns right after Stop. x3 each:

| # | how the pass ends | expected on `cap` |
|---|---|---|
| B6a | Stop about 10 ms after the punch-out (the punch runs to its end) | punch clip start 48480, ends exactly at 96000 (length 47520, source offset 0); the existing clip's piece after it starts at 96000, source offset O0 + 96000, ends at L0; the original before 48480 intact |
| B6b | Stop at about 1.5 s, inside the punch | punch clip ends at S, not S + 480; the existing clip resumes at S with source offset O0 + S and ends at L0 |
| B6c (optional) | press Record at about 1.5 s (punch out on the fly) | as B6b |

A clip ending before 96000 in B6a means a full punch was cut short; report it with S and the take file's length
(at a positive offset the tail is 0, so a take short by less than one buffer is the capture, not the crop).
Optional failing-first: B6b once at `wintest/1736-cr` (`200b02d18`): the punch clip ends about 480 past S and the
existing clip resumes there.

## C. ASIO4ALL 48 kHz / 256, loop on In 3, `wintest/1736-cr2-with-1737`
```
git switch -C t1736cr21737 fork/wintest/1736-cr2-with-1737     # d6b7789ec
cargo build --release -p soundcraft
cargo test -p soundcraft-playback -- delay_compensation compensation_of_the_block input_latency
```
Check 25 PASS (Model 12, the per-exe ASIO4ALL profile for this exe path) before claiming the Model 12; check the
returned level on In 3 first.

C3: rerun exactly as in `1736-cr-windows-plan.md` (2 Maximizers on src, compensation on, record offset -480,
punch 3-5 s, pre-roll and post-roll on, Stop about 10 ms after the punch-out, x3): the clip covers 144000-240000,
pulses inside at the 0-insert value - 480 (165 against 163 at `36110355`), no pulse lost at the end.

C5 (optional, the crop with device timing): B6a and B6b on In 3 with the same setup; the same clip boundaries are
expected (the start follows the device timing; the end is 96000 in B6a and S in B6b).

## D. Report
Per run: head SHA, driver, buffer, B3/B4/B6/C3 results (every clip on `cap` and S for B6), the WASAPI fallback log
line, WARN/ERROR lines in app.log, build and test results (counts and failures), and anything that differs from
the expectations. Restore the p5 profile and run c25 after ASIO.
