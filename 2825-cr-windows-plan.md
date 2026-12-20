# #2825 CodeRabbit round (2026-12-20): Windows runs for the MIDI-offset stuck-note fix

PR #2825 (Global MIDI Playback Offset) stays at `pt8/global-midi-offset` **e40ec15a3**. The fix for CodeRabbit
4990501306 touches the mix's real-time code (`crates/mix/src/strip.rs` `render_instrument`) and is **NOT pushed to
the PR**. It sits on the fork test branches below and waits for these runs and the user's OK.

| Branch (fork) | Head | What it is |
|---|---|---|
| wintest/2825-cr | 5983de937 | e40ec15a3 + the fix: when a track's effective MIDI offset (own + global) changes during playback, its held clip notes get a note-off at the block start, `held` is cleared and the block chases (as a seek). A pitch held by a live key is left to the key's release. No allocation; nothing cut while stopped |
| wintest/2825-cr-with-1737 | f72a80a28 | TEST ONLY: wintest/2825-cr merged with `30e367ace` (main 04403a0d0 + #1737 as wintest/1737-stale-stamp c7b408905), the same base as the other g12pub with-1737 heads. Clean merge |

Mac checks at both heads: fmt and `clippy --workspace --all-targets -D warnings` clean; mix, engine, playback and
ui-egui tests pass except the known ui-egui `it` failures (toolbar ×2 and the Audio Unit flakes plugin_drag /
plugin_manager / plugin_slot, all failing on `main` here). The new test
`soundcraft-mix` `tests::a_midi_offset_changed_during_playback_leaves_no_note_hanging` fails at e40ec15a3 (the skipped
note gets no note-off) and passes at 5983de937.

Rules as in `pub-windows-plan.md`: fresh `SOUNDCRAFT_CONFIG_DIR`, `--control 0`, no system setting changed, private
target dir per head (delete it afterwards). Hosts as in HANDSON-PLAN §0: Model 12 at 48 kHz on WASAPI; ASIO4ALL
through the per-exe host profile (Model 12 only; check 25 PASS first).

**Why audio, not MIDI bytes:** SoundCraft has no external MIDI output, so the clip notes cannot be sent to `SYN` or a
virtual synth for byte logging. The note-on/note-off counts are covered by the unit test; on Windows the check is an
instrument track and its sound: a stuck note is a tone that does not stop.

## Setup (both hosts)

- `keys`: instrument track, `subtractive_synth` (default patch), output Main. One MIDI clip 0–8 s:
  - a long note C3 (pitch 48) from 1.0 s to 5.0 s;
  - sixteenth notes E3 (52) every 0.125 s, 0.1 s long, from 1.0 s to 5.0 s (so any change time hits a note that
    just started or is about to end);
  - nothing after 5.0 s. With the synth's release, the output must be silent from about 5.5 s on.
- Play from 0 and let it run to 8 s before Stop (the stuck note shows while playing: Stop itself ends held notes).

## 1. Build and tests (each head)

```
git fetch fork wintest/2825-cr wintest/2825-cr-with-1737
git checkout --detach <head>
set CARGO_TARGET_DIR=E:\sc-2825cr-target-<plain|asio>  &  set CARGO_BUILD_JOBS=6
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-mix -p soundcraft-engine -p soundcraft-playback -p soundcraft-ui-egui --no-fail-fast
cargo build --release -p soundcraft                         (plain head, WASAPI)
cargo build --release -p soundcraft --features asio         (ASIO head)
```
`tests::a_midi_offset_changed_during_playback_leaves_no_note_hanging` must pass. Known failures that are not ours:
`toolbar_keyboard_activation…`, `toolbar_fit…` (and a one-off `plugin_manager` flake). Report anything else.

## 2. WASAPI (plain head wintest/2825-cr)

WASAPI has no audio loopback on this rig (In 1 is silent). Use a read-only WASAPI loopback capture of the Model 12
output endpoint if the harness has one (no system setting changed); otherwise WASAPI is judged by health/xrun and
the replies, and the sound judgement comes from section 3.

- MO1 global, Preferences: play from 0. At about 2.0 s open Setup › Preferences › MIDI, set Global MIDI Playback
  Offset 0 → 5000, OK. At about 3.0 s set it 5000 → 0, OK. At about 4.0 s set 0 → −5000, OK. Let it play to 8 s, Stop.
  Expect: C3 cut and restruck at each change (one short gap), no tone after about 5.5 s (+ the offset), `audio.health`
  clean, no xrun.
- MO2 global, scripted (exact timing): the same three changes with `event.midi_track_offsets {global: N}` at 2.0,
  3.0, 4.0 s. Repeat 3 times with the change times moved by +0.03, +0.06, +0.09 s (to land on different E3 note
  edges).
- MO3 per-track: MO2 with `event.midi_track_offsets {track: <keys>, offset: N}` (global 0), same values and times.
- MO4 stopped (regression): Stop, change global 0 → 5000, play from 0. Expect the notes 5000 samples late, no cut at
  play start, no stuck note.
- Record health/xrun counts for every run; if a loopback capture exists, the RMS of 6.0–8.0 s must be below
  −70 dBFS.

## 3. ASIO4ALL (ASIO head wintest/2825-cr-with-1737)

Loopback SUB OUT L → In 3 as in HANDSON-PLAN §0. `cap`: mono audio track, input In 3, output `none`, armed. Record
each pass (0–8 s) instead of play, so `cap` holds what `keys` sounded.

- MA1–MA3: MO1–MO3 on this host (MA1 through Preferences OK).
- MA4: MO4.
- Measure per take: RMS of `cap` 6.0–8.0 s below −70 dBFS (a stuck note is a steady tone far above that); the C3
  envelope shows one gap per change, not a doubled attack without a gap. Record xruns and `audio.health`.
- For contrast only (optional): one MA2 pass at e40ec15a3 + 30e367ace is NOT needed; the unit test already shows the
  failure at e40ec15a3.

Results go to `issues/global-midi-offset/2825-cr-results.md`. After both hosts pass, and with the user's OK, 5983de937
is fast-forwarded onto `pt8/global-midi-offset` and 4990501306 gets its reply
(`coderabbit/2825-cr-reply-draft.md`).
