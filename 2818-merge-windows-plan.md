# Windows plan: #2818 merged with #1736's CodeRabbit head (2026-12-20, heads updated for #1736-cr2)

## Branches (fork mtlcl410; the PR branch `g01/input-offsets` is NOT pushed)
- `wintest/2818-merged-1736cr` = `449b10db4` (a fast-forward of `e12219819`): the PR branch candidate.
  - `e12219819`: #2818's head `1e547221c` + a merge of #1736's head `200b02d18` (the CodeRabbit fixes, see
    `1736-cr-windows-plan.md`). Conflicts resolved:
    - `engine/io/record.rs`: `finish_recording` returns `Finished { clips, before_start }` and applies the
      input offsets; `before_start` is judged per track with its input offset (shift = placement offset - input
      offset).
    - `ui-egui/app/playback.rs`: the punch tail = round trip + `punch_compensation(record_start)` (the stamps'
      compensation) + |min(0, record offset + the earliest input offset of the plan's takes)|.
    - `ui-egui/app.rs`: preferences load sanitizes the input offsets, then `follow_record_offset()`.
  - `b2c5606fb`: a merge of #1736's punch-out crop fix `4ecea751a` (see `1736-cr2-windows-plan.md`); no textual
    conflicts, the new test's `Take` gains `input_offset: 0`.
  - `449b10db4`: a test that a take an input offset moves wholly before the record start is reported (CodeRabbit
    4989530616).
- `wintest/2818-merged-1736cr-with-1737` = `01c725a31` (a fast-forward of `40b5365e3`): TEST ONLY, never for
  merging. `wintest/1736-cr-with-1737` (`361103553`) + a merge of `e12219819`, then a merge of `449b10db4` (both
  clean). ASIO4ALL recording needs #1737's input-first open. fmt, workspace clippy -D warnings and the
  engine/playback/ui-egui lib tests passed on macOS at both heads.
- The cases in A-D below are unchanged; E is new (the punch-out crop). If A-D already ran at `e12219819` /
  `40b5365e3`, rerun A (build + tests), B3/B4, C3 and E at the new heads.

## How the numbers below follow from the code (48 kHz)
- A take's shift = placement offset - its input offset; placement offset = measured - record offset, where
  measured = the device-timed offset (ASIO) or the delay compensation alone when untimed (WASAPI).
- Take sample k lands at `record_start + k - shift`: an input offset X moves the take X later, a record offset
  R moves it R later (R = -480 -> 480 earlier).
- Punch: the clip is the take cut to the punch; source offset = (punch-in - record_start) + shift.
- Punch tail (how long input continues after the punch-out) = round trip (both latencies reported, < 1 s) +
  the stamps' compensation + |min(0, R + min X over the takes)|. If the tail fell short the clip would end
  early by the missing samples; that is the merge's check.
- Maximizer = 71 samples; 2 Maximizers = 142.

## Test scope
Audio-path PR: WASAPI + ASIO4ALL at these heads (Core Audio on the Mac). Placement with every input offset 0 must
match `1736-cr-windows-plan.md` B3/C1-C3 exactly; the input-offset cases must match #2818's earlier Windows
results (ASIO4ALL In 3 / 256: +639 with no offset, exactly +-480 with +-480 on input 3).

## A. Build + tests (`wintest/2818-merged-1736cr`)
```
git fetch fork wintest/2818-merged-1736cr wintest/2818-merged-1736cr-with-1737
git switch -C t2818m fork/wintest/2818-merged-1736cr
git log -1 --format=%H        # 449b10db4...
cargo fmt --all --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
cargo test -p soundcraft-engine --lib -- input_offset before_the_record_start kept_spans
cargo test -p soundcraft-ui-egui --lib -- input_offset punch_tail record_offset before_the_record_start punch_out
cargo test -p soundcraft-ui-egui --test it -- input_offsets
```
Known failures elsewhere: `toolbar_keyboard_activation`, `toolbar_fit`,
`plugin_drag::an_instrument_dropped_on_an_instrument_slot_becomes_the_instrument` (fails on #1736 too); flaky
under load: `agents::tests` token-file tests, `plugin_manager` tests, `strip_silence`. Note any other failure and
whether it passes alone. Use a private `CARGO_TARGET_DIR` per head.

## B. WASAPI (TASCAM Model 12, shared, 48 kHz / 480), `wintest/2818-merged-1736cr`
Structural only (the WASAPI input is silent): read clip `start`, `length` and source `offset`. Script
`~/sc-results4/hw-loop/pdc-1736mm/run.py` (device = Model 12 WASAPI, ignore the pulse analysis). `cap` records
In 1 (say so if another input is used and set the ranges on it). Set offsets by command, e.g.
`ui.audio_device {"input_offsets":[{"first":1,"samples":-4800}]}`, and clear with `[]`; read the reply's list
back before each run. Every pass: 2 Maximizers on `src`, compensation on, record offset -480, punch 1-2 s
(48000-96000), pre-roll OFF (record_start = 48000), playback on past the punch, Stop about 10 ms after the
punch-out. Log line "recording placed without device timing" expected on every pass. x2 each.

| # | input offsets | cap: start / length / offset (expected) | tail (expected) |
|---|---|---|---|
| B1 | none | 48000 / 48000 / 622 | 142 + 480 = 622 smp (12.96 ms) |
| B2 | In 1: +480 | 48000 / 48000 / 142 | 142 smp (2.96 ms) |
| B3 | In 1: -4800 | 48000 / 48000 / 5422 | 5422 smp (112.96 ms) |
| B4 | In 1: -4800, `cap2` on In 2 with none | cap 48000 / 48000 / 5422; cap2 48000 / 48000 / 622 | 5422 smp (earliest offset) |
| B5 | In 2: -4800 (not cap's input) | 48000 / 48000 / 622 (cap unchanged) | 622 smp |
| B6 (optional) | In 1: +4800 | 52178 / 43822 / 0 (take starts after the punch-in; pre-roll off) | 142 smp |

B1 must equal `1736-cr-windows-plan.md` B3. In B3/B4 a length under 48000 (e.g. 43200) means the tail ignored
the input offset (the merge's `earliest_input_offset` term); report it. B2 with offset 142 (not 622 or -338)
shows the offset applied once.

B7 (optional, the merged `before_start`): record offset 0, In 1: -96000, no punch, a ~1 s take from 0. Expected:
no clip, the take file removed, status "No clip was placed: after the offset, the take fell before the record
start". With In 1: -47000 instead (no inserts), a clip is kept: start 0, source offset 47000, length = take length - 47000
(about 1000).

## C. ASIO4ALL 48 kHz / 256, loop on In 3, `wintest/2818-merged-1736cr-with-1737`
```
git switch -C t2818m1737 fork/wintest/2818-merged-1736cr-with-1737     # 01c725a31
cargo build --release -p soundcraft
cargo test -p soundcraft-playback -- delay_compensation compensation_of_the_block input_latency
```
Check 25 PASS (Model 12, the per-exe ASIO4ALL profile for this exe path) before claiming the Model 12. `cap`
records In 3, `src` plays pulses.wav to Main; check the returned level first. P1 = first pulse's timeline
position - 48000 (pulses 2-3 listed). V = the 0-insert value of C1 on this run (about 640; 639 at #2818's
earlier test head).

C1. Plain take (no inserts, compensation on, record offset 0, no input offset), ~4.3 s from 0, x4: P1 = V,
within 1 sample, 4 of 4. Then 2 Maximizers on `src`, compensation on, x2: P1 = V; off: V + 142.

C2. Per-input offset applied once (no inserts, compensation on, record offset 0), x2 each:

| input offsets | P1 expected | applied twice would give | not applied |
|---|---|---|---|
| In 3: +240 | V + 240 | V + 480 | V |
| In 3: -480 | V - 480 | V - 960 | V |
| In 4: +480 (not cap's input) | V | | |

C3. Punch tail: 2 Maximizers on `src`, compensation on, record offset -480, punch 3-5 s (144000-240000),
pre-roll (at least 0.1 s) and post-roll on, Stop about 10 ms after the punch-out, x3 each. The clip must cover 144000-240000 exactly (length
96000) and no pulse may be lost at the end.

| input offsets | pulses inside, vs nominal | tail beyond round trip + 142 |
|---|---|---|
| none | V - 480 | 480 smp |
| In 3: +240 | V - 240 | 240 smp |
| In 3: -4800 | V - 5280 | 5280 smp (110 ms) |
| In 3: +4800 | V + 4320 | 0 |

The none row must equal `1736-cr-windows-plan.md` C3. A short clip in the -4800 row (ending near 235200) means
the tail ignored the input offset.

C4. Smoke: open, Apply x3, driver switch; the input offsets list survives Apply and a relaunch
(preferences), and `[]` clears it.

## E. Punch-out crop (#1736 `4ecea751a`, CodeRabbit 4989530639)
A take placed later than the one the punch tail is sized for (a positive record offset, or a take whose input
offset is less negative than another take's) used to run past a punch-out inside the punch range, and the range
(the selection) kept that part over what the track held there. Now a punch-out or Stop inside the range ends the
range at that point; a punch that runs to its end must still end exactly at the selection end.

Setup for every pass: no inserts, compensation on, pre-roll off (record_start = 48000), post-roll on, playback past
the punch, punch 1-2 s (48000-96000). Existing material first: a plain ~4.3 s pass from 0 on `cap` (and on `cap2`
where used) at record offset 0 with no input offsets; note each clip (start 0, length L0, source offset O0). Then
set the offsets below and record the punch pass over it. Read every clip on the track afterwards (start, length,
source offset). S = the stop point: the position `transport.status` returns right after Stop (say if Stop moved the
playhead elsewhere). Run B (WASAPI) on `wintest/2818-merged-1736cr` and C (ASIO4ALL, `cap` on In 3) on
`-with-1737`, x3 each.

| # | offsets | how the pass ends | expected |
|---|---|---|---|
| E1 | record offset +480, no input offsets | Stop about 10 ms after the punch-out (the punch runs to its end) | the punch clip ends exactly at 96000 (WASAPI: start 48480, length 47520, source offset 0: placed 480 later, tail 0); the existing clip's piece after it starts at 96000 with source offset O0 + 96000 and ends at L0; the original before the punch clip intact |
| E2 | record offset +480, no input offsets | Stop at about 1.5 s, inside the punch | the punch clip ends at S, not S + 480; the existing clip resumes at S with source offset O0 + S and ends at L0 |
| E3 | record offset 0; `cap` (In 1 / ASIO In 3): -4800; `cap2` (another input): none | (a) Stop about 10 ms after the punch-out; (b) Stop at about 1.5 s | tail 4800 (sized for `cap`). (a) both punch clips end exactly at 96000 (WASAPI: `cap` start 48000 / length 48000 / source offset 4800, `cap2` 48000 / 48000 / 0); both existing pieces resume at 96000. (b) both punch clips end at the same S (`cap2` not about 4800 later) and each track's existing clip resumes there |
| E4 (optional) | as E2 | punch out on the fly (press Record at about 1.5 s) instead of Stop | as E2 |

A punch clip ending before 96000 in E1/E3a means a full punch was cut short; report it with S and the take file's
length. At a positive record offset the tail is 0, so on WASAPI the take holds only what was captured up to the
punch-out: if E1 ends short by less than one buffer (480) and the take file is that short too, say so; that is the
capture, not the crop. Optional
failing-first: E2 and E3b once at the old heads `e12219819` (WASAPI) / `40b5365e3` (ASIO): there the punch clip of
the later take ends about 480 (E2) or 4800 (E3b, `cap2`) past S and the existing clip resumes that much later.

## D. Report
Per run: head SHA, driver, buffer, the tables filled in (E: every clip on `cap` / `cap2` and S), the WASAPI fallback log line, the offsets list as the
command replied, WARN/ERROR lines in app.log, build and test results (counts and failures), and anything that
differs from the expectations. Restore the p5 profile and run c25 after ASIO.
