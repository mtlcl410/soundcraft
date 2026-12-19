# Windows plan: #1737 stale capture stamp fix (2026-12-19)

Hand this to the Windows peer when the user queues it (not sent from this task).

## Branch (fork mtlcl410; the PR branch `work/g01-monitor` is NOT pushed, still `4667e8920`)
- `wintest/1737-stale-stamp` = `c7b408905817ae3974899b38296a99c63775fc66`: `4667e8920` + one commit
  ("Time a pass's placement only when it has audio takes to place"). This is the PR branch candidate.
- No merge of main (the PR conflicts with main; no reviewer asked for a merge).

## What changed
`complete_take` (crates/ui-egui/src/app/playback.rs) now calls `placement_offset` only when the pass has audio
takes to place. A MIDI-only pass no longer measures its heard start against the capture moment the recorder kept
from an earlier audio take, so the WARN "recording placed without the device timing: N samples between capture
and playback" is gone for those passes. Audio passes are unchanged (arming clears the stamp; the 1 s limit and its
warning stay). New test: `a_midi_only_pass_after_an_audio_take_is_not_timed_by_that_take` (failed before the fix
with the INFO placement line logged for the MIDI-only pass).

Mac at `c7b408905`: fmt, `clippy --workspace --all-targets -D warnings`, tests of playback (169), engine (469) and
ui-egui (401 unit) pass.

## Test scope
Audio-path PR: WASAPI + ASIO4ALL at this head; Core Audio done on the Mac (no Core Audio-specific change).

## A. Build + tests
```
git fetch fork wintest/1737-stale-stamp
git switch -C t1737ss fork/wintest/1737-stale-stamp
git log -1 --format=%H        # c7b408905...
cargo fmt --all --check
cargo build --release -p soundcraft --features asio
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p soundcraft-playback --features asio -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-ui-egui
cargo test -p soundcraft-ui-egui --lib -- a_midi_only_pass_after placement round_trip
```
Known failures: toolbar_keyboard_activation, toolbar_fit; flaky under load: strip_silence, the mix stream racing
test, plugin_manager tests. Use a private `CARGO_TARGET_DIR` for this head.

## B. ASIO4ALL (Model 12, 48 kHz / 256), analog loop SUB OUT L -> In 3, virtual MIDI keyboard (as in W-12/W-13)
Confirm the Model 12 is the ASIO4ALL device first (host profile; check 25). This PR alone has no reset reopen
(#1775): if the input is unavailable after launch, one Apply brings it back (known limit, note it).
1. An audio-only take: one audio track on In 3 record-enabled, no MIDI track armed; record a pulse pass (~4 s).
   Expect the usual "recording placed" line with the device timing and the take at the usual offset (~641 samples
   on this rig).
2. Right after, a MIDI-only pass: disarm the audio track, arm one MIDI track on the virtual keyboard, record ~4 s
   playing a few notes. Expect:
   - NO `WARN recording placed without the device timing: N samples between capture and playback`;
   - no "recording placed" line at all for this pass (it is not timed now);
   - the notes placed where played (as before).
   Repeat the MIDI-only pass once more (two in a row after the audio take; the old head warned on both).
3. Then an audio take again (step 1's setup): placed at the usual offset (~641), the "recording placed" line with
   the device timing, no WARN.
4. Optional: one audio + MIDI pass: the audio take timed as in 1, MIDI placed as before.
Save app.log and the session; grep the log for `recording placed` and `WARN` and list each pass's lines.

## C. WASAPI (Model 12, shared): structural smoke
1. Smoke as before: open by name and as default, Apply x3, rate cycle; monitor smoke pass (`ring_frames` at target,
   `ring_trimmed` 0, no xruns); no new WARN/ERROR in the log.
2. Steps B1-B3 on WASAPI (the Model 12's WASAPI input is silent on the loop, so read the clips structurally): the
   audio take logs the placement line as `4667e892` did on WASAPI (compare with a run of that head if unsure); the
   MIDI-only pass after it logs no placement line and no WARN; the next audio take logs the placement line again.

## Report
Per step: PASS/FAIL, the log lines, the offset in B1/B3, and anything unexpected. Results go to
`~/sc-results4/reviews/1737-stale-stamp-windows-results.md`.
