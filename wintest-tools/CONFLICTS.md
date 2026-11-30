# wintest/asio-1937: conflicts (TEST ONLY, never published)

Head = #1937 Wait for Note `wait-for-note` bcce9333 + `git merge e58a5b1b` (#1737).
No merge of `main` was needed: both sides contain main's #1872.

## Textual conflicts

1. `crates/playback/src/lib.rs`, `crates/playback/src/tests.rs`: `Shared` fields.
   - #1937 added `event_start`; #1737 added `output_latency` and `heard`. All kept, in the struct and in every fixture.
2. `crates/playback/src/record.rs`:
   - `Shared`: #1937's `lead` and #1737's capture-time fields are all kept.
   - Both sides' new methods are kept (`without_device`/`receive`, and `input_latency`/`first_capture`).
   - `arm()` does both: it sets `lead` (`LEAD_PENDING` with `lead_later`) and calls `clear_first_capture()`.
3. `crates/ui-egui/src/app/audio.rs`: #1737's `reopen_audio()` (close first, input first), with #1937's resets inside it (`lost_output`, `lost_input`, `record_ready_lost`). Same as the 1936 head.
4. `crates/ui-egui/src/app/playback.rs`:
   - `start_play`: #1937's resets, then #1737's `settle_take_tail()`.
   - `start_recording`: #1937's version, with `settle_take_tail()` after `leave_record_ready()`.
   - `finish_recording`: #1937's `settle_note_lead(true)` runs first, then #1737's punch-tail split. The note lead places the plan before the tail decision.
   - `TransportRequest::Record`: #1937's `record(false)` / `record(true)`, which already has the QuickPunch punch-out.
5. `crates/ui-egui/src/i18n/zh-hans.tsv`: both sides' rows kept.

## Build fix

- #1937's unit test `the_autosave_keeps_the_take_plan_moved_to_where_the_audio_starts` builds a `Recording` without #1737's `placement_offset`.
- Added `placement_offset: 0`.

## Judgement: Wait for Note × #1737 placement (two integration changes)

#1737 places a take by when its first captured sample was heard against when the record start was heard (`placement_offset`). Wait for Note starts the playhead past the start point, by the delay to the waited event. Two changes make the merged head place those passes as each PR does alone.

1. `Cmd::PlayFromEvent` now sets `pass_started = true` (in `crates/playback/src/callback.rs`), as `Cmd::Play` does in #1737.
   - Without it, a pass that a note started never gets an exact pass stamp. `heard_at` then projects from the latest callback.
   - With it, the stamp names the event's playhead, `from + event_start`. That is where #1937 moves `plan.start` for a linear pass.
2. A Loop Record pass that a note started opens with `lead` frames of silence (#1937). Its first captured sample is therefore `lead` past the loop start.
   - New field `SoundApp::loop_lead`, set in `settle_note_lead_by` for loop passes.
   - `complete_take` takes it and times the placement at `plan.start + loop_lead`, which is the sample the pass stamp names.
   - Without this, the take would be moved by the lead twice: once by the silence, once by the measured offset.
   - This is what round 3's W15 (loop pass started by a note, pulse alignment) checks. On Windows: every pulse of (b), started by a note, must equal (a), started by Play.

Not covered: a WASAPI or ASIO input that never reports its latency. Such a pass is placed by the record offset only, as #1737 does for any pass.

## Clippy fix

- `handle_transport` was at cognitive complexity 31/30 after the merge.
- #1737's capture handling in the session-reset branch moved into `fn drop_old_capture(&mut self)`, unchanged.
