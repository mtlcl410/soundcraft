# #2829 sfaok round (2026-12-21): Windows runs for the MIDI take start of a punch on the fly

PR #2829 (Punch on the fly at the audio engine's playhead) is at `fix/2827-punch-on-the-fly` **9692da962** on the fork.
sfaok (CHANGES_REQUESTED, 12-20) found that a note played right after a punch on the fly is placed before the MIDI
take's start (`record_start` is now the audio engine's playhead), so a short note is dropped and a held one starts
late at the punch-in. The fix below is **NOT on the PR**. It sits on fork test branches and waits for these runs and
the user's OK.

| Role | Branch (fork) | Head | What it is |
|---|---|---|---|
| B plain (WASAPI) | `wintest/2829-sf` | **4c0e9c501** | 9692da962 + 9c1584f28 (MIDI take start) + eb8c9227e (loop end) + 4c0e9c501 (arming) |
| B ASIO | `wintest/2829-sf-with-1737` | **29ee465f1** | `wintest/fix-otf-punch-playhead-with-1737` 2d35e73d2 (the #1737 test base of the earlier otf runs) + the three commits |
| A' ASIO (old PR head) | `wintest/fix-otf-punch-playhead-with-1737` | 2d35e73d2 | the PR before this fix (shows the lost note) |
| A ASIO (audio baseline) | `wintest/main-76c0a0cfd-with-1737` | 847047198 | main + #1737, as in `asio-plan.md` |

`git fetch fork wintest/2829-sf wintest/2829-sf-with-1737` and check each head with `git log -1 --format=%H`.

What the fix does: the audio thread writes down where the player was hearing as the pass was begun (the playhead
less the age of the Record press and the output latency, like the place of any entry), once, at the first callback
that writes for the pass. Two atomics in `MidiFeed`, no allocation or locks. The MIDI take of a pass punched in on
the fly starts there; the audio takes keep the engine's playhead.

eb8c9227e: a punch read while the engine stands at the loop end starts at the loop start (sfaok's second point).
4c0e9c501: the input used to be armed before the playhead was read, with the MIDI take begun in between, and a
callback in that gap placed the take one buffer late (1 of 30 on the Mac loop). `Recorder::arm` now reads the playhead
on both sides of arming and arms again when a callback moved it (INFO log line "... armed again"); on the #1737 head
the first-capture latch is cleared on each arming.

Rules as in `pub-windows-plan.md`: fresh `SOUNDCRAFT_CONFIG_DIR`, `--control 0`, no system setting changed, private
target dir per head (delete it afterwards). **JOBS: `CARGO_BUILD_JOBS=6` at most, never two builds at once.** Setup is
HANDSON-PLAN §15: `keys` instrument (subtractive_synth) on `SYN`, armed, output none; Model 12 at 48 kHz, buffer 256.
120 bpm: a tick is 25 samples.

## 1. Build and tests (each head)

```
git checkout --detach <head>
set CARGO_TARGET_DIR=E:\sc-2829sf-target-<plain|asio>  &  set CARGO_BUILD_JOBS=6
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-playback -p soundcraft-engine -p soundcraft-ui-egui --lib --no-fail-fast
cargo build --release -p soundcraft                         (plain head, WASAPI)
cargo build --release -p soundcraft --features asio         (ASIO head)
```
New tests that must pass: `record::tests::the_input_is_armed_again_when_the_playhead_moves_as_it_is_armed` (playback),
`a_punch_on_the_fly_at_the_loop_end_starts_at_the_loop_start` (ui-egui),
`tests::a_note_played_right_after_a_punch_on_the_fly_is_inside_the_midi_take` (playback) and
`app::playback::tests::a_note_played_right_after_a_punch_on_the_fly_is_in_the_midi_take` (ui-egui). On the ASIO head,
`cargo fmt --check` shows a diff in `crates/engine/src/io/record.rs` that comes from the #1737 base (2d35e73d2 has it
too): not ours, report it only. Known failures that are not ours: `toolbar_keyboard_activation…`, `toolbar_fit…`, a
one-off `plugin_manager` flake.

Mac results at these heads: fmt/clippy clean, lib tests playback 143 / engine 576 / ui-egui 558 pass (with-1737:
199 / 583 / 574). Core Audio hands-on at 4c0e9c501, 30 punches: audio pulse offset − B = 0 on 30/30 and 30/30 MIDI notes
kept at their played offsets (`pt-compare/g12/handson-mac/otf-punch-midi-sf/results.md`).

## 2. MIDI case M1: a short note right after a punch on the fly (both hosts, B heads; A' on ASIO)

Tracks: `keys` as above, plus `src` (pulses.wav to the main bus) and `cap` (the loop input, output none, armed) so
the same pass also gives the audio placement (section 3). 10 passes:

1. Locate 0, `transport.play`. Wait for the position to pass 1.30 s + 0.03 s × pass.
2. Send `transport.record`. As soon as the reply arrives, busy-wait d = 0.5 ms + 0.5 ms × pass (0.5 to 5 ms), then
   send SYN note-on C3 (48), busy-wait 2 ms, note-off. Log the reply time, d and the note length (perf counter).
3. Wait for 4.3 s, Stop, wait 1.5 s, read the session.

Log per pass: the MIDI clip's start, each note's start and length in samples (start ticks × 25 + clip start), note
start − MIDI clip start, audio clip start − note start.

Expect on B: **10/10 notes kept**, each 2 ms long (1 to 4 ticks), note start − MIDI clip start ≈ (d + MIDI transit) ×
48 samples (a few dozen to a few hundred, never negative), the note before or at the audio clip start (audio clip
start − note start ≥ 0, below one buffer + latency). On A' some short notes go missing (whichever land between the
press and the next callback), and the rest start at the MIDI clip's start. A held variant is optional: the same with a
300 ms note; on B it starts where played, on A' some start late at the punch-in.

## 3. Audio otf placement A/B (as before)

- **ASIO4ALL** (per-exe host profile, Model 12; check 25 PASS first; In 3 level check first: pulses back at 0.1 or
  more, else report and run no ASIO cases): exactly `asio-plan.md` section 1, 12 punches each, on **A 847047198** and
  **B 29ee465f1**. Report per punch (pulse offset − B baseline, clip start − press position). B must match the
  2d35e73d2 results of the 12-18 run (offset − B = 0 on all 12; clip start = engine position at the press). The
  fix only moves the MIDI take start, so B's audio numbers must not change.
- **WASAPI** (B plain 4c0e9c501): the input is silent on this rig, so the audio check is structural: the `cap` take's
  clip start equals the engine position at the press (as logged by M1), 10/10.

## 4. Health and results

`audio.health` after each set: xruns, late_callbacks, worst_load. app.log: any "placed without device timing" line, and the count of "armed again" lines.
Results to `pt-compare/issues/otf-punch-one-buffer-early/2829-sf-windows-results.md`: per host a table of M1 (pass, d,
kept, note start − MIDI clip start, audio clip start − note start) and the audio A/B table. With both hosts passing and
the user's OK, 9c1584f28, eb8c9227e and 4c0e9c501 are fast-forwarded onto `fix/2827-punch-on-the-fly`.
