# ASIO4ALL test plan: otf punch fix and Click track strip, both with #1737 (2026-12-18)

Windows, ASIO4ALL (UFX through ASIO4ALL, the per-exe host profile), 48 kHz, buffer 256. Release builds from the fork
(mtlcl410/soundcraft). All three heads are TEST-ONLY, not for merging.

| Role | Fork branch | Commit | What it is |
|---|---|---|---|
| A: baseline | `wintest/main-76c0a0cfd-with-1737` | 847047198 | main 76c0a0cfd + #1737 head 4667e8920 (merge) |
| B: otf fix | `wintest/fix-otf-punch-playhead-with-1737` | 2d35e73d2 | A's tree + 9692da962 (the otf fix) + one unit test |
| C: click | `wintest/click-track-strip-with-1737` | 049115a82 | click-track-strip 2ac19b581 (on #1936 ee0bc4b63) + #1737 |

A was chosen over the existing wintest heads because it sits on the same main as B. Its code differs from B's only by
9692da962 (checked with `git diff`; B's other commit adds only a unit test). The existing #1737 heads (309b1bbfa etc.)
also carry other PRs.

Rig: In 3 is the analog loop. SUB OUT → In 3 carries the main mix, so anything played to the main bus (pulses, click)
comes back on In 3. Check before each set: `audio.health` gives `device` = ASIO4ALL, `sample_rate` 48000,
`buffer_frames`/running 256, `silent` false. Leave the UFX/TotalMix settings alone during a set.

## 1. otf punch: A vs B, 12 punches each

Same method as the Core Audio hands-on (`~/sc-results4/pt-compare/g12/handson-mac/otf-punch-playhead/run.py`, results.md
there), with In 3 as the capture input:

- Session 48 kHz. Track `src` plays `pulses.wav` (a one-sample pulse every second) to the main bus. Track `cap`:
  input In 3, output none, record-enabled. Fresh config dir per head, control port only.
- Baseline B: a take from stop (locate 0, record about 5 s). Pulse offset in the take = k·48000 + B. Do it again at
  the end of the set: both must agree.
- 12 punches on the fly: locate 0, `transport.play`, `transport.record` at a spread of times between 1.3 and 1.62 s,
  stop at 5.3 s. For each take, find the pulses for k = 2, 3, 4 and record (pulse offset − B).
- Also record each take's clip start next to the engine position at the Record press, if the script can read both.
  With #1737 the take's audio is placed from the record stamp the audio thread latches. When the devices report both
  latencies, the pulse offset is fixed by that stamp, not by the punch-in point. The otf fix then mostly moves the
  clip's left edge (where the take starts) to the engine's playhead. Both columns are needed to tell the two apart.
- From app.log, record any "recording placed without device timing" / "without the device timing" line. On such a
  take, placement falls back to the record offset alone, so the punch-in point decides the pulse offset (the
  main-without-#1737 case, where A should show −256/−512 misses and B should not).
- `audio.health` after each set: xruns, late_callbacks, worst_load.

Expected: B = 0 on all 12 punches, with the clip start equal to the engine position at the press. A may show whole-buffer
misses in the clip start. It shows them in the pulse offset only on takes placed without device timing. Report a
table like the Core Audio one: per punch (offset − B, clip start − press position), for A and for B.

## 2. Click track strip and count-off on head C

C only needs to build and run on ASIO4ALL: the click is output only. Same cases as the Core Audio run
(`~/sc-results4/pt-compare/g12/handson-mac/click-track-strip/run.py`, results.md):

- Capture: a record pass on `cap` (In 3, output none) captures the main mix through SUB OUT → In 3, so the click level
  is read from In 3. 120 BPM, Options › Click on, a pass of about 4.3 s from stop, median peak of seven beats (the bar's
  accent is +2.6 dB).
- H0 no Click track (as on main), H1 Click track at 0 dB (expect H0 −3 dB: mono strip, −3 dB pan law), H2 Click track
  fader −20 dB (expect H1 −20.0 dB), H3 Click track muted (expect the loop floor), H4 back to 0 dB, unmuted (expect
  H1 ± 0.1 dB).
- Count-off: Count Off on, 2 bars of 4/4 at 120 BPM, then the same record pass from stop.
  - `ui.inspect` while it counts: `countoff` gives `bar`/`bars`/`left`, and the transport stands at the start for 4 s.
    Eight clicks are heard, the first of each bar accented.
  - The take starts after the count-off, so the count-off clicks are not in it. The take's first click (the
    metronome's downbeat at the start) must sit at the same offset B as in a pass without count-off (measure B
    with H1, no count-off, first).
  - Record take placement (first click − B) and any "placed without device timing" log line. Known combine-time
    risk on this head: #1737 latches the record stamp on the first callback after Record. During a count-off the
    transport already counts as playing while it stands at the start, so the stamp may be taken about 4 s too early.
    Placement then falls back to the record offset alone (or worse). A nonzero (first click − B) here is that
    combine issue, not a click bug. Report it with the numbers; nothing to fix on the Windows side.
  - Stop during the count-off: nothing recorded, status "Stopped during the count-off: nothing was recorded."
- `audio.health` after each pass: xruns 0, late 0.

Report: the H0–H4 table (median peak, vs H1, verdict), the count-off checks, and health.
