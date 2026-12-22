# #2821 reference alignment + 5 batched CodeRabbit threads (2026-12-21 pt): Windows runs

PR #2821 (Retrospective Record), PR branch `pt8/retrospective-record` stays at **0bf0f5c8e** (not pushed).

| Branch (fork mtlcl410, TEST ONLY, fast-forward pushed 2026-12-22) | Head | Host |
|---|---|---|
| wintest/2821-pt | 5543acee6fd5357ab2463b548e2d433bed0576a2 (e03a41264 + merge of main 1965d66d4 with the MIDI Input Filter wired in + the adversarial-review fixes) | WASAPI |
| wintest/2821-pt-with-1737 | 07272470a211410e17822bcce8db4b2e781ae850 (fast-forward of a8294e2ed; tree = C0 head wintest/c0-1736-1737-main 55dde7292 (#1736 + #1737 + main) merged with wintest/2821-pt) | ASIO4ALL (per-exe host profile, Model 12, check 25 PASS first) |

This REPLACES the 12-21 version of this item (mq89 on e03a41264 / a8294e2ed): run only these heads.

`git fetch fork wintest/2821-pt wintest/2821-pt-with-1737`; check both heads with `git log -1 --format=%H`.

What changed (reference measured in batch 11, case 11-19):
- A key held over the loop end is ONE note, as long as it was held, running past the loop end (the clip stays the
  loop). The round mark now carries the exact number of rounds (was capped at two).
- A locate while playing (`transport.locate`, ruler click, or `transport.play {from}` while playing) starts the
  buffer over: notes before it and a key held across it are dropped; the clip starts where the playback landed.
- Retrospective Record while playing makes the clip up to the playhead and starts over from there: a second one
  adds only what was played since.
- Main merged (reviewer request): the MIDI Input Filter in effect when the playback began (or the buffer last started
  over) keeps messages out of the retrospective clip.
- A second Retro of the same playback clears and stretches nothing: each note goes into the MIDI clip where it was played
  (the first clip, also after it was trimmed or cut), else into a new clip over that free stretch.
- A second Retro round a loop ADDS its notes to the loop clip the first made (first notes kept); one Undo takes back only
  the second. Outside a loop the second clip starts where the first ended and does not cut it.
- Adversarial fixes (two rounds): a late callback never places an event before the last one kept; a Locate past the loop
  end lands at the loop start; Retro after the engine marked the end does not start over; round marks are not counted as
  lost; outside a loop the second clip starts where the first ended; what is kept up to a Stop just after a wrap is placed
  round the loop; input lost on the way in is counted as lost (also when nothing is kept).
- CodeRabbit: events that arrive between the callback's MIDI read and an applied Stop are kept ahead of the Stop
  mark (4997676453); an event heard more than one short loop round back is placed by every round, not before Play
  (4997676463); Play after a playback that ended by itself starts a fresh buffer (4997676471); the reply has
  `confirmed` and the status line says when the Stop mark did not come in time (4997676476). 4997676467 no longer
  applies (moves start over).

Rules as in pub-windows-plan.md: fresh SOUNDCRAFT_CONFIG_DIR, `--control 0`, no system setting changed, private
target dir per worktree (delete it afterwards). JOBS: CARGO_BUILD_JOBS=4 for the build, 2 for tests; never two
builds at once. Setup as HANDSON-PLAN §15: `keys` instrument on `SYN`, armed; Model 12 48 kHz; 120 bpm.

1. `cargo build --release -p soundcraft`; `cargo test -p soundcraft-playback -p soundcraft-engine -p soundcraft-ui-egui --lib`
   (Mac: 165 / 834 / 789 at 5543acee6fd5357ab2463b548e2d433bed0576a2; 228 / 844 / 814 at 07272470a211410e17822bcce8db4b2e781ae850).
   New tests: playback `retrospective_midi_held_over_many_rounds_gets_one_mark_with_the_number_of_rounds`,
   `retrospective_midi_heard_before_the_play_stays_at_the_play_start_after_many_short_rounds`,
   `retrospective_midi_that_arrives_after_the_queue_was_read_and_before_the_stop_comes_ahead_of_its_mark`,
   `a_locate_while_playing_is_marked_like_a_play_after_what_was_played_before_it`; engine
   `a_retrospective_take_keeps_a_note_let_go_past_the_clip_end_whole_and_the_clip_after_it`; ui-egui
   `retrospective_record::{a_key_held_over_the_loop_end_is_one_note_running_past_it,
   a_key_held_over_several_rounds_is_one_note_as_long_as_it_was_held, a_locate_while_playing_starts_over_where_it_lands,
   a_locate_inside_the_loop_starts_over_round_the_same_loop, a_retrospective_record_while_playing_starts_over_from_the_playhead,
   a_play_after_the_playback_ended_by_itself_starts_over, a_stop_the_engine_never_marked_is_told}`.
2. Regression on each host: RR1-RR5, RR7, RR8 (x10), RR9 variant as in the 0bf0f5c8e runs. Same results expected;
   RR8 replies now carry `confirmed: true`.
3. New cases on each host (same shapes as the Mac script
   `pt-compare/g12/handson-mac/retrospective-record/run_cr.py`, tags in brackets):
   - PT1 [RR10 shape] loop 1.0-2.0, C3 on at 1.8 (round 0), off at 1.2 in round 1 (x2) and round 2 (x2), E3 1.3-1.5.
     Expect ONE C3 from ~1.8 s whose length is the held time (~0.4 s / ~1.4 s), past the clip end; clip 48000+48000; E3 as played.
   - PT2 no loop, play 0: C3 at 1.0, D3 on at 1.8, `transport.locate` 6.0 at 2.0, D3 off 0.3 s later, E3 at ~7.0,
     Stop ~7.5 (x3). Expect one clip from 288000 to the stop with E3 only (no C3, no D3).
   - PT2b loop 1.0-3.0: C3 at 1.3, locate 2.0 at ~1.6, E3 0.25 s later (x3). Expect clip 48000+96000, E3 only.
   - PT2c two quick locates (6.0, then 9.0 0.3 s later), D3 held across both, E3 at ~9.9 (x3). Expect clip from 432000, E3 only.
   - PT3 play 0, C3 at 1.0, Retro at 2.0 while playing (playback continues), E3 at 3.0, Stop 3.5, Retro, Retro (x3).
     Expect clip 0..~96000 with C3, clip ~96000..stop with E3 only, third Retro recorded 0.
   - PT5 select 0-1.0, Play (ends by itself), at once `transport.play {from: 3.0}`, E3 0.4 s later, Stop (x5).
     Expect a clip from 144000 with E3.
   - ADV1 loop 1.0-1.5, C3 on at 1.3, off after 3 wraps (x2): one C3, length = held time.
   - ADV2 loop 1.0-2.0, C3 on at 1.8, locate 1.5 in round 1, C3 off, E3 (x3): C3 dropped, E3 kept.
   - ADV3 one playback: C3, Retro, D3, Retro, E3, Retro, C4, Stop, Retro, Retro: clips C3 | D3 | E3 | C4, last recorded 0.
   - ADV4 Stop/Play burst x10 (D3 played, three Stop+Play pairs back to back, C3, Stop + Retro at once): clip holds C3 only, confirmed true.
   - ADV5 loop 1.0-2.0, C3 held over a wrap, play from 5.0, C3 off, D3 at 5.5, locate 1.5, E3 (x3): only E3.
   - FLT (Input Filter) play 0, `setup.midi_input_filter {filter: [cc]}` BEFORE Play, C3 + CC1 at ~0.5 s, Stop, Retro
     (x2): clip has the note and NO controller. Then `{mode: all}` before Play and `{filter: [cc]}` switched on DURING the
     playback (x2): the controller IS kept (filter from playback start). Reset with `{mode: all}` (`{filter: []}` does not clear it).
   - F2 loop 1.0-3.0: C3 at 1.3, D3 at 2.5, Retro at 2.8 while playing, `edit.separate {tracks: [keys], at: 96000}`, E3 at
     1.6 in the next round, Stop, Retro (x3): two pieces, 48000+48000 with C3 and E3, 96000+48000 with D3; nothing cleared;
     one Undo removes only E3.
   - F2L as F2, but instead of the cut, `clip.edit_lock {clips: [<first clip id>], value: true}` (x3): the locked clip keeps
     C3 and D3 only, unchanged and still locked; E3 goes into a new clip laid over it; status "Retrospective Record: 1 clip(s)";
     one Undo removes only the new clip. Unlock it afterwards.
   - LOOP2 loop 1.0-3.0: C3 at 1.5, Retro at 2.2 while playing, E3 at 1.3 in the next round, Stop, Retro (x3): ONE clip
     48000+96000 holding C3 and E3; one Undo leaves C3 only.
   - BURST (new, from the c2821pt round): Stop and Retrospective Record sent back to back (pipelined in one write if the
     script can), then Retrospective Record again: ONE clip from play start to Stop, the second one recorded 0. Variant: a
     controller sent just before the pipelined Stop: it is in that one clip; no extra clip after it.
   Every case: start each rep on a NEW playlist (or an emptied track) so nothing from an earlier rep is left (a second
   Retrospective Record adds into whatever MIDI clip is under its notes, so a leftover clip takes notes and looks like a
   duplicate), and dump every clip of the track after each rep (start, length, every note start/pitch/length, controller
   count). Controllers: `session.inspect` gives note counts only; save (`session.save`) and read the session file:
   tracks[].playlists[active_playlist].clips[].content.Midi.sequence.ctrls (ticks relative to the clip start, 25 samples a
   tick at 120 bpm / 48 kHz).
4. Record xruns and late callbacks for every run. Results to `issues/retrospective-record/2821-pt-results.md`, with a
   per-host table: case, runs, pass count, note starts/lengths in samples, xruns.

Mac Core Audio results at 10a593155 (full set) and 5543acee6fd5357ab2463b548e2d433bed0576a2 (subset PT2 / FLT / LOOP2 / F2 at 49dfb0341, F2 / F2L at d2e3993fc, all PASS, xruns 0) (all PASS, xruns 0): PT1 one C3 of 19450 (1 wrap, 0.402 s) / 67350-67400 (2 wraps);
PT2 / PT2b / PT2c clip from the locate target with E3 only; PT3 two clips (C3 | E3), third recorded 0; PT5 clip from 144000;
ADV1 one C3 of 62275 (1.295 s); ADV2-ADV5 as expected; RR8 10/10 confirmed; FLT (1,0) x2 and (1,1) x2; LOOP2 one clip with
C3 and E3, one Undo leaves C3.
