# Windows plan: a restart during a record pass ends the pass (stacked on #2454)

2026-12-20. Local PR candidate `pt10/restart-ends-pass`, stacked on #2454 (`c600c6153`). No PR is open and nothing
is posted. Run this at the END of the current queue.

## Branches (fork mtlcl410, TEST ONLY, new, no force)
| Branch | Head | What it is |
|---|---|---|
| `wintest/restart-ends-pass` | `00fb032d8b4ec4c81083659ae3f84cb806643a8b` | `c600c6153` (#2454) + one commit: Play, Play Edit, `transport.play {from}` and Half-Speed during a record pass end the pass; Go to End that ends a pass stops at the end |
| `wintest/restart-ends-pass-with-1737` | `422f712a6939d016adb19dcb2e632d8a24b76513` | TEST ONLY: `wintest/2454-merged-main-with-1737b` (`309b1bbfa` = #2454 + #1737 `4667e8920`, the head of the earlier #2454 ASIO runs) merged with the candidate. One conflict (the `PlayFrom` arm), resolved by keeping that head's `settle_take_tail()` before a jump. Never for merging |

The g12pub-era #1737 base `30e367ace` (main `04403a0d0` + `c7b408905`) no longer takes #2454 cleanly: 7 conflicts in
`app/playback.rs` against main's punch-tail rework (plus `tests.rs`, `widgets.rs`), i.e. a full merge of main into
#2454, which is not ours to do now. So the ASIO head uses the same #1737 base as #2454's own ASIO runs.

## What changed (what to look for)
During a record pass (normal, punch, QuickPunch-style punch-in while playing, Loop Record), after the pass rolled:
| Command | Recording | Transport | The take |
|---|---|---|---|
| `transport.play {"from": X}` | ends at the press | plays on from X in a line, not recording | record start → press |
| `transport.play {}` (Play button) | ends at the press | plays from the edit selection (insertion point; a range plays once), not recording | record start → press |
| `transport.play_selection` (Play Edit) | ends at the press | as Play | record start → press |
| `transport.half_speed` | ends (Stop) | stops; insertion as after Stop (with Insertion Follows Playback off: the insertion point); speed stays 1.0 | record start → press |
| `transport.go_to_end` | ends at the press | STOPS at the session end (before: played on from the end) | record start → press |
| `markers.recall` | goes on (unchanged, #2454) | does not move | to the Stop |
A Loop Record pass ends with the take Stop at the press would leave. One undo step "Record" per pass.

## Test scope
Audio-path change (where an audio take is cut). WASAPI structural on the plain head, ASIO4ALL recorded audio on the
with-1737 head; Core Audio on the Mac.

## A. Build and tests (plain head; private target, delete it afterwards)
```
git fetch fork wintest/restart-ends-pass wintest/restart-ends-pass-with-1737
git switch -C t-restart fork/wintest/restart-ends-pass
git log -1 --format=%H        # 00fb032d8b4ec4c81083659ae3f84cb806643a8b
set CARGO_TARGET_DIR=C:\sc\restart-target
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-ui-egui --lib -- app::playback::tests      # 30 pass on the Mac
cargo test -p soundcraft-engine -p soundcraft-playback -p soundcraft-ui-egui --no-fail-fast
```
Mac: all pass except `shared_controls::toolbar_keyboard_activation_…` and `toolbar_fit::every_section_fits_…`
(both fail on main too). New/changed tests: `a_locate_during_a_record_pass_ends_the_take_there_and_plays_on` (now
locate and `play {from}`), `go_to_end_during_a_record_pass_ends_the_take_and_stops_at_the_end`,
`play_and_play_edit_during_a_record_pass_end_the_take_and_play_the_selection`,
`half_speed_during_a_record_pass_stops_and_keeps_the_take`, `restarts_during_loop_record_end_the_pass`.

## B. WASAPI structural (Model 12, 48 kHz shared, plain head)
Fresh `SOUNDCRAFT_CONFIG_DIR` per case, `soundcraft.exe --control 0`, no system setting changed. The WASAPI input is
silent, so this checks structure only. Session: `track.new {"name":"Gtr","format":"mono"}` (input In 3) and
`track.new {"name":"Synth","kind":"instrument"}`, both armed (`mix.record_arm`); MIDI from `SYN` (a C3 every 250 ms,
120 ms long); a clip on a third, unarmed track ending at 12 s (so the session end is 12 s);
`options.insertion_follows_playback` false.

Each case: `transport.locate {"at": 192000}` (4 s), `transport.record {}`, wait until `transport.status` position
> 6 s, note the position P, send the command, then poll `transport.status` 3 times 0.3 s apart. Then
`transport.stop` (if still playing), `session.inspect`: each clip of tracks 1 and 2 (start, end, notes), the undo label
(`edit.undo` label / history length), `transport.status`, `ui.inspect` record button state.

| Case | Command | PASS |
|---|---|---|
| W1 | `transport.play {"from": {"seconds": 9}}` | `recording` false right after; position runs from 9.0 s; clips 4 s → P (±1 buffer); no note after P in the MIDI clip |
| W2 | `transport.play {}` | not recording; position runs from 4.0 s (the insertion point); clips end at P |
| W3 | `edit.select {"start": {"seconds": 1}, "end": {"seconds": 2}}` during the pass, then `transport.play_selection {}` | plays 1.0 → 2.0 s once and stops; clips end at P; after the stop the insertion is at 1 s |
| W4 | `transport.play_selection {}` with no selection change | as W2 |
| W5 | `transport.half_speed {}` | stopped at once; position (stopped) = 4.0 s; clips end at P; then `transport.play {}`: plays at normal speed (position advances ~1 s per s) |
| W6 | `transport.go_to_end {}` | stopped at 12.0 s; clips end at P |
| W7 | Loop Record (`options.loop_record` true, selection 4-6 s), each of W1, W2, W5 at the 2nd round | the loop pass ends; W1 plays on past 6 s with no wrap; W2 plays 4-6 s once; W5 stops; the loop takes are what Stop leaves |
| W8 | punch on the fly: `transport.play {}` from 4 s, `transport.record {}` at about 5 s, then W1 at about 7 s | the take runs from the punch-in to P |
| W9 | regression: `markers.add {"at": 96000, "number": 1}`, `markers.recall {"number": 1}` mid-pass | recording goes on; after Stop the insertion is at 2 s |
| W10 | regression: `transport.play {}` while playing, NOT recording | nothing changes (no restart) |
Exactly one undo step per case (one "Record"); one take file per armed audio track; record xruns.

## C. ASIO4ALL (with-1737 head, recorded audio)
```
git switch -C t-restart-1737 fork/wintest/restart-ends-pass-with-1737
git log -1 --format=%H        # 422f712a6939d016adb19dcb2e632d8a24b76513
set CARGO_TARGET_DIR=C:\sc\restart-asio-target
cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-ui-egui --lib -- app::playback::tests
copy C:\sc\restart-asio-target\release\soundcraft.exe E:\soundcraft2026\asio-host\soundcraft.exe
```
Per-exe ASIO4ALL host profile (`restore.ps1` + `verify.ps1`), Model 12 only, 48 kHz / 256. Check 25 PASS in the same
session before claiming Model 12; In 3 is the analog loopback. Level-check In 3 first.

- C1 pulse take ended by a locate. Pulse file at 0 on its own track (−20 dBFS click every 0.25 s from 0.1 s), Gtr mono
  on In 3 armed, `record_offset` 0, Click off. `transport.locate` 0, `transport.record {}`, let it run to about 6.3 s
  (log the position P at the press), then `transport.play {"from": {"seconds": 9}}`, play 2 s, Stop.
  PASS: one Gtr clip from 0 to P (±1 buffer, 256 samples); every pulse before P is in it (count them: pulses at
  0.1 + 0.25·k s for all k with 0.1 + 0.25·k < P − latency), each within ±32 samples of the source pulse; no pulse
  from after P and nothing from the 9 s playback in the take; the file has no frames past the clip end.
- C2 the same with a ruler-style `transport.locate {"at": {"seconds": 9}}` (#2454's path) as the control: same
  clip end rule, same pulse positions as C1.
- C3 the same pass ended by `transport.play {}`: clip 0 → P with every pulse before P, the transport then plays from 0
  not recording; and by `transport.half_speed {}`: clip 0 → stop point, stopped, speed 1.0.
- C4 the same pass ended by `transport.go_to_end {}` (session end 12 s): clip 0 → P, stopped at 12 s.
Restore the host profile (p5) and run c25 after.

## D. Report
`E:\soundcraft2026\results\restart-ends-pass\<wasapi|asio>\steps.txt` + `session.inspect` JSON + captures. Send back:
heads, A counts (and failures by name), W1-W10 and C1-C4 PASS/FAIL with P and the clip ends, C1 pulse count and the
worst pulse error in samples, xruns.
