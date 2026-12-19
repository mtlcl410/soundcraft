# Windows plan: #1736 CodeRabbit fixes (2026-12-20)

## Branches (fork mtlcl410; the PR branch `work/g01-record-placement` is NOT pushed)
- `wintest/1736-cr` = `200b02d18`: the PR branch candidate, a fast-forward of the #1736 head `381def189`:
  - `685098c86` tail settlement in a helper (`SoundApp::run` complexity after a merge with main)
  - `f124bf7e0` the punch tail sized by the compensation and speed of its own stamps
  - `0fc642e66` Quit (control channel) during a tail keeps the take's autosave
  - `5fc8f8eae` the autosaved plan follows a record offset changed while recording
  - `73aa12717` the take placed by the input latency latched with its first capture
  - `dfa5fd43a` a frame stamped with the compensation of the block that rendered it
  - `b853ccc78` Core Audio latency read only when the device name is unique (macOS only)
  - `200b02d18` status text when the offset moves a whole take before the record start
- `wintest/1736-cr-with-1737` = `361103553`: TEST ONLY, never for merging. `wintest/1736-merged-main-with-1737`
  (`de5bd648e`) + a merge of `200b02d18`. ASIO4ALL recording needs #1737's input-first open.

## Test scope
Audio-path PR: WASAPI + ASIO4ALL at these heads (Core Audio on the Mac). Expected placement is the same as at
`381def189` / `de5bd648e`; the fixes change edge cases (tail length, latched latencies, autosave), not the
plain placement.

## A. Build + tests (`wintest/1736-cr`)
```
git fetch fork wintest/1736-cr wintest/1736-cr-with-1737
git switch -C t1736cr fork/wintest/1736-cr
git log -1 --format=%H        # 200b02d18...
cargo fmt --all --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
cargo test -p soundcraft-playback -- delay_compensation compensation_of_the_block input_latency report_of
cargo test -p soundcraft-engine --lib -- before_the_record_start without_device_timing kept_spans
cargo test -p soundcraft-ui-egui --lib -- punch_tail tail quit record_offset before_the_record_start
```
Known failures elsewhere: `toolbar_keyboard_activation`, `toolbar_fit`; flaky under load: the `agents::tests`
token-file tests, `plugin_manager` tests, `strip_silence`. Note any other failure and whether it passes alone.
Use a private `CARGO_TARGET_DIR` per head.

## B. WASAPI (TASCAM Model 12, shared, 48 kHz / 480), `wintest/1736-cr`
The Model 12's WASAPI input is silent on the loop, so placement is read from the placed clip (structural), as at
`381def189`. Same scenario script as before (`~/sc-results4/hw-loop/pdc-1736mm/run.py`, device = Model 12 WASAPI,
`cap` on any input, record offset 0, ignore the pulse analysis).
1. Smoke: open by name and as default, Apply x3, rate cycle; Playback Engine shows the output latency as not
   reported; no new WARN/ERROR.
2. Untimed PDC table: src and master x 0/1/2 Maximizers x compensation on/off, one ~4.3 s pass from 0 each.
   Read clip `start` and source `offset`:

   | WHERE | 0 on / off | 1 on / off | 2 on / off |
   |---|---|---|---|
   | src (playing track) | | | |
   | Master 1 | | | |

   Expected: compensation on: `start` 0, `offset` 0 / 71 / 142; off: `offset` 0 in every cell. The log line
   "recording placed without device timing" on every pass.
3. Punch at record offset -480: 2 Maximizers on src, compensation on, punch 1-2 s, Stop about 10 ms after the
   punch-out. Expected: the clip covers the whole punch (start 48000, length 48000), source offset consistent
   with 480 + 142.
4. Quit during a tail through the control port: record offset -48000 (a 1 s tail), punch 1-2 s, playback on
   past the punch; within 0.5 s after the punch-out send `app.quit` on the control port (no save prompt for this
   path). Expected: the app exits; the autosave folder keeps the take's session (a leftover with the take plan);
   relaunching offers recovery, and the recovered take covers the punch. Before `0fc642e66` the autosave could be
   dropped. Repeat 3x.
5. Optional: record offset -96000, a ~1 s take from 0 without a punch. Expected: no clip, the take file removed,
   status "No clip was placed: after the offset, the take fell before the record start" (`200b02d18`).

## C. ASIO4ALL 48 kHz / 256, loop on In 3, `wintest/1736-cr-with-1737`
```
git switch -C t1736cr1737 fork/wintest/1736-cr-with-1737     # 361103553
cargo build --release -p soundcraft
cargo test -p soundcraft-playback -- delay_compensation compensation_of_the_block input_latency
```
Check 25 PASS (Model 12, the per-exe ASIO4ALL profile for this exe path) before claiming the Model 12. `cap`
records In 3, `src` plays pulses.wav to Main, record offset 0, one ~4.3 s pass from 0 per cell; P1 = first
pulse's timeline position - 48000 (pulses 2-3 listed). Check the returned level first.
1. PDC table:

   | WHERE | 0 on / off | 1 on / off | 2 on / off |
   |---|---|---|---|
   | src (playing track) | | | |
   | Master 1 | | | |

   Expected: compensation on = the 0-insert value in every column (about 640 on this rig; 639 / 642 at
   `de5bd648e`); off = that value + 71 per Maximizer.
2. Plain take x4 (no inserts, compensation on, record offset 0): P1 equal to the 0-insert value above, within
   1 sample, 4 of 4.
3. Punch tail: 2 Maximizers on src, compensation on, record offset -480, punch 3-5 s, post-roll on, Stop about
   10 ms after the punch-out. Expected: the clip covers 144000-240000, every pulse inside at the 0-insert value
   - 480 (the offset moves it earlier by 480), no pulse lost at the end, x3.
4. Smoke: open, Apply x3, driver switch.

## D. Report
Per run: head SHA, driver, buffer, the tables, the WASAPI fallback log line, the quit/recovery result, WARN/ERROR
lines in app.log, build and test results (counts and failures), and anything that differs from the expectations.
