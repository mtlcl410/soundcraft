# #2821 CodeRabbit round (2026-12-20): Windows runs for the audio-callback fixes

PR #2821 (Retrospective Record) is at `pt8/retrospective-record` **f6830d98b** on the fork. Three more commits that
change UI and docs only (808308e5d, f13044deb, de26d23c1) are local and not pushed yet. The callback fixes below are
**NOT on the PR**. They sit on the fork test branches and wait for these runs and the user's OK.

| Branch (fork) | Head | What it is |
|---|---|---|
| wintest/2821-cr | **0bf0f5c8e** | f6830d98b + the UI/docs commits above + the callback fixes: afbaa7489 (first-round position, 4990500717), 3ebc3712e (Stop mark, 4990500722), 34f4179dd (Play mark, 4990647580), c7a1d4791 (loop round marks, 4990500714), 0bf0f5c8e (move on with the engine's Play, 4990810540) |
| wintest/2821-cr-with-1737 | **756569fed** | TEST ONLY: the ASIO head (#1737 merged) + wintest/2821-cr. Hand-resolved: the callback's Play runs #1737's `latch_record_before_jump` and puts the Play mark; its Stop clears `rolling` and puts the Stop mark |

What the callback now does (all lock-free, no allocation: marks go into the existing retrospective queue, with 8
places kept free for Play/Stop marks):
- **Stop mark** when it applies a Stop while playing, or the transport stops at the end of what it played. After a
  Stop, Retrospective Record waits for it (up to 100 ms), so the last notes before Stop are in the clip.
- **Play mark** (numbered by `Player::play`) when it applies a Play. A new playback lets go of what came before its
  Play's mark (old-playback events after a new document or a quick Stop + Play). A move (PlayFrom while playing) moves
  the buffer on only at its mark.
- **Round marks** before the next kept event, one for each loop round between (two at most), by the round the event
  was heard in. A key held for a whole round or more covers the loop.

Mac checks at both heads: `cargo fmt --check` and `clippy --workspace --all-targets -D warnings` are clean. Lib
tests: playback, engine and ui-egui all pass (wintest/2821-cr: 155 / 791 / 734; with-1737: 211 / 798 / 750). Every new test fails without its fix.

Rules as in `pub-windows-plan.md`: fresh `SOUNDCRAFT_CONFIG_DIR`, `--control 0`, no system setting changed,
private target dir (delete it afterwards). Setup is HANDSON-PLAN §15: `keys` instrument (subtractive_synth) on `SYN`,
armed; Model 12 at 48 kHz. 120 bpm: a beat is 24 000 samples, 960 ticks.

**WASAPI** uses `wintest/2821-cr` 0bf0f5c8e. **ASIO4ALL** uses `wintest/2821-cr-with-1737` 756569fed (per-exe host
profile, Model 12; check 25 PASS first).

1. Build and test: `cargo test -p soundcraft-playback -p soundcraft-engine -p soundcraft-ui-egui --lib`.
2. **RR1–RR5** exactly as in HANDSON-PLAN §15 (RR5 judged by the corrected expectation: a key let go after Stop is
   1 tick). Same expected results as the ab7b46e32 runs.
3. **RR6** (first-round position): select a loop 1.0–3.0 s, loop playback on. Send a SYN note-on C3 **at the same
   moment as** `transport.play` (script both back to back), and the note-off about 0.5 s later. Stop at about 2.5 s,
   then `event.retrospective_record {}`. Expect a clip 1.0–3.0 s whose C3 starts at 1.0 s (48000, ±1 buffer). Repeat
   3 times. Log the note start in samples.
4. **RR7** (regression): the same loop, play, wait for one wrap, then send a note-on just after the wrap (within
   20 ms) and a note-off 0.3 s later. Expect the note near the loop end of the round before, or at the loop start if it
   was heard after the wrap. It must NOT be at the play start of a later round.
5. **RR8 – Stop, then Retrospective Record at once** (3ebc3712e): play from 0 (no loop). Send note-on C3 at 1.0 s.
   Then, in ONE script burst with no wait between them: note-off C3, `transport.stop`, `event.retrospective_record {}`.
   Expect one clip from 0 to the Stop with C3 about 1.0 s long (not 1 tick), and `lost: 0`. Repeat 10 times; log how
   many give the full length. Before the fix most of these gave a 1-tick C3 (the release came in after the clip).
6. **RR9 – a new document, then Play at once** (34f4179dd), if scriptable. Play from 0. Then, in ONE burst: note-on
   E3 (data1 64), `session.new` (or reopen the test session), set up `keys`/`SYN` armed again, `transport.play`, then
   note-on/off C3 0.3 s later, Stop, `event.retrospective_record {}`. Expect the clip to hold C3 only, no E3. If the
   reset and setup cannot be sent in one burst without a dialog, do the closest variant: note-on E3,
   `transport.stop` and `transport.play` back to back. The second playback's clip must hold no E3. Repeat 5 times.
   Mark it **not scriptable** if neither works.
7. **RR10 – a key held across 2+ loop wraps** (c7a1d4791): loop 1.0–2.0 s (one-second rounds), loop playback on,
   play. Send note-on C3 at about 1.8 s in the first round. Hold it through **two wraps**, then send note-off at about
   1.2 s in the third round. Send note-on/off E3 within one round (1.3–1.5 s) after that. Stop, then
   `event.retrospective_record {}`. Expect a clip 1.0–2.0 s where C3 covers the loop: two notes, 1.8 s → 2.0 s and
   1.0 s → 1.8 s (the second ends where the first began), and E3 as played. Before the fix C3 was two notes with the
   second ending at 1.2 s. Repeat with the release in the **second** round (one wrap, about 1.2 s). Then C3 is
   1.8 → 2.0 s and 1.0 → 1.2 s.
8. **RR11 – release during a move** (0bf0f5c8e): loop 1.0–2.0 s, play, note-on C3 at about 1.8 s, let the loop wrap,
   then in ONE burst: note-off C3 and `transport.play_from` 5.0 s (or the PlayFrom command). Play a note at about 5.5 s,
   Stop, `event.retrospective_record {}`. Expect C3 as two notes (1.8 → 2.0 s and 1.0 → the release), not a 1-tick
   note; the 5.5 s note in place. Repeat 5 times.
9. Record xruns for every run.

Results go to `issues/retrospective-record/2821-cr-results.md`, with a per-host table: case, runs, pass count, note
starts/lengths in samples, xruns. After both hosts pass, and with the user's OK, the callback commits are
fast-forwarded onto `pt8/retrospective-record`. Then 4990500717, 4990500722, 4990647580, 4990500714 and 4990810540 get
their replies (drafts: `coderabbit/round-1220c/2821-callback-replies-draft.md`).
