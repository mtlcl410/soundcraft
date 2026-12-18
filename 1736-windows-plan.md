# Windows plan: #1736 after merging main (2026-12-19)

Hand this to the Windows peer when the user queues it (not sent from this task).

## Branches (fork mtlcl410; the PR branch `work/g01-record-placement` is NOT pushed)
- `wintest/1736-merged-main` = `381def189dea03e9d202df5381924c3e95153c03`: the PR branch candidate.
  `c2a039e05` + merge of main `a21719166` (`9df8c51d0`, to resolve conflicts) + `37fc66965` (latency docs) +
  `4d02c5d6f` (pt-BR / zh-Hans rows dropped, rule 16) + `381def189` (the delay compensation is taken out also
  without the device timing).
- `wintest/1736-merged-main-with-1737` = `de5bd648e` (full SHA: `git rev-parse fork/wintest/1736-merged-main-with-1737`):
  TEST ONLY, never for merging. `9df8c51d0` + merge of #1737 `4667e8920` (`d3675d907`: one `InputRing::clear`,
  `Player::with_device` takes the state generations, FreeBSD gates dropped as on main, the reset request in its own
  method for the complexity limit; #1737's docs not merged) + merges of `4d02c5d6f` and `381def189`. ASIO4ALL needs it.

## What changed with the merge (what to look for)
- main's #1893 rule: WASAPI's output report is not taken (`latency::report_of`). So on WASAPI a take has no round trip
  (log: "recording placed without device timing ... latencies false").
- `381def189`: without the device timing the take is still moved by the delay compensation its record stamp
  included (`HeardStamps::take_start_compensation`), so on WASAPI it is placed by **record offset − compensation**:
  with compensation on, a take lands where the 0-insert take does; off, uncompensated inserts on the playing track or
  the master delay it (+71 per Maximizer). The punch-out also waits for the compensation without a round trip.
- Takes stream from disk after Stop (main #2499); a take moved by its placement offset streams too.
- The timed delay-compensation placement (`next_heard` + `mix.latency`, `c2a039e05`) is unchanged (ASIO, Core Audio).

## Mac results (UFX, Core Audio 48 kHz / 256, `9df8c51d0` and again at `381def189`: identical; release, Out 4 -> In 6, peak 0.275)
P1 (first pulse − where it was played; pulses 2-3 equal):

| Maximizers on | 0 on / off | 1 on / off | 2 on / off |
|---|---|---|---|
| src (playing track) | 0 / 0 | 0 / +71 | 0 / +142 |
| Master 1 | 0 / 0 | 0 / +71 | 0 / +142 |

Logs: `~/sc-results4/hw-loop/pdc-1736mm/` (`run.py`; `src.out`, `master.out` at 9df8c51d; `*-381def18.out` and `out2/` at 381def18).

## Test scope
Audio-path PR: WASAPI + ASIO4ALL at the final heads; Core Audio done on the Mac.

## A. Build + tests (`wintest/1736-merged-main`)
```
git fetch fork wintest/1736-merged-main wintest/1736-merged-main-with-1737
git switch -C t1736mm fork/wintest/1736-merged-main
git log -1 --format=%H        # 381def189...
cargo fmt --all --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
cargo test -p soundcraft-playback -- delay_compensation report_of wasapi      # PDC stamps (incl. without an output latency) + main's WASAPI rule
cargo test -p soundcraft-engine --lib -- placement_offset_plays without_device_timing kept_spans   # streamed moved take, untimed PDC
cargo test -p soundcraft-ui-egui --lib -- punch_tail round_trip placement
```
Known failures elsewhere: toolbar_keyboard_activation, toolbar_fit; flaky: strip_silence, the mix stream racing
test, plugin_manager tests; `plugin_drag::an_instrument_dropped_on_an_instrument_slot_becomes_the_instrument` fails on
main `a21719166` too on the Mac (installed plug-ins) - note whether it fails on Windows and on main there.
Use a private `CARGO_TARGET_DIR` per head; don't share one target between worktrees (a shared one mixed crates on the
Mac today).

## B. WASAPI (Model 12, shared), `wintest/1736-merged-main`: structural + the untimed PDC placement
The Model 12's WASAPI input is silent on the loop, so placement is checked structurally from the placed clip.
1. Smoke as before: open by name and as default, Apply x3, rate cycle; Playback Engine shows output latency
   "not reported" and an input latency; no new WARN/ERROR in the log.
2. Untimed PDC placement (the Mac scenario `~/sc-results4/hw-loop/pdc-1736mm/run.py`, device = Model 12 on WASAPI,
   `cap` on any input, record offset 0; ignore the pulse analysis, read the clip): WHERE = src and master x 0/1/2
   Maximizers x compensation on/off, one ~4.3 s record pass from 0 each. For each pass record the clip `start` and
   `offset` (source offset) from the saved session, and the app.log line "recording placed without device timing".
   Expected (L = 71 per Maximizer; record offset 0; nothing else moves the take):
   - compensation on: `offset` = L × count (0 / 71 / 142) and `start` = 0, i.e. the take moved earlier by the
     compensation, so the pulse (if it were heard) lands at the 0-insert position;
   - compensation off: `offset` = 0 for every count (nothing to take out; the inserts then delay what is heard);
   - the log line on every pass, with "latencies false".
   A WASAPI capture that starts later than the record start shows as a constant extra `start`/`offset` shift in
   every row of one run; compare rows against the 0-insert row of the same run.
3. Record offset still applies on top: one pass at record offset -480 with 2 Maximizers, compensation on: offset
   = 142 + 480 = 622 (start 0).
4. Punch tail: punch 1-2 s with 2 Maximizers, compensation on, Stop shortly after the punch-out: the clip covers the
   whole punch (start 48000, length 48000).

## C. ASIO4ALL 48 kHz / 256, `wintest/1736-merged-main-with-1737`: the PDC placement table on In 3
```
git switch -C t1736mm1737 fork/wintest/1736-merged-main-with-1737     # de5bd648e
cargo build --release -p soundcraft
cargo test -p soundcraft-playback -- delay_compensation
```
Check 25 PASS (Model 12, the per-exe ASIO4ALL profile for this exe path) before claiming the Model 12. The Windows
loopback is back on Model 12 ch 3: `cap` records **In 3**, `src` plays pulses.wav (0.5 one-sample pulses at k*48000)
to Main, `cap` output none, armed, record offset 0. One ~4.3 s record pass from 0 per cell; P1 = first pulse's
timeline position - 48000 (pulses 2-3 listed). Check the returned level first (peak well above the noise; stop if not).
Same scenario as `~/sc-results4/hw-loop/pdc-1736mm/run.py` (copy it; set `LOOP_IN = "In 3"`, the device to the
Model 12 ASIO4ALL driver; the newer control channel needs the `auth` token from `SOUNDCRAFT_CONTROL_TOKEN_FILE`,
which the script already sends).

| WHERE | 0 on / off | 1 on / off | 2 on / off |
|---|---|---|---|
| src (playing track) | | | |
| Master 1 | | | |

Expected: compensation on = the 0-Maximizer value (about 640 on this rig, ASIO4ALL under-reports; 9a8c9f41d gave
641 / 639) in every column; compensation off = that value + 71 per Maximizer. Before the fix (c6c85b64d) it was
644 / 715 / 786 with compensation on.
Optional, if time: WHERE = other (empty track, output none) and rec (`cap`): on = off = the 0 value.

Also C1 smoke: open, Apply x3, driver switch; rate switch is #1749's.

## D. Report
Per run: head SHA, driver, buffer, the P1 tables, the WASAPI fallback log line, WARN/ERROR lines in app.log, build and
test results (counts and failures), anything that differs from the expectations above.
