# wintest/asio-1965: conflicts (TEST ONLY, never published)

Head = the loop-punch fix `wintest/loop-punch-drops-loop` 3e9f341f (on #1912) + `git merge e58a5b1b` (#1737).
No merge of `main` was needed: both sides contain main's #1872.

## Textual conflicts

1. `crates/playback/src/callback.rs`, `Cmd::Recording`.
   - The PR moved the body of `Cmd::Recording` into `AudioState::set_recording()`, so that its new `Cmd::RecordingInLine(at)` can share it.
   - #1737 added one line there: `self.record_begun = r.then(|| self.shared.heard.latest_record());`.
   - Resolution: the PR's structure, with #1737's line moved into `set_recording()`. Both paths (`Recording` and `RecordingInLine`) now latch the record stamp.
2. `crates/ui-egui/src/i18n/zh-hans.tsv`: both sides added rows at the same place. Both kept.

## Build fix after the merge

- The PR's new test fixtures (`armed_clip_with_input`, `playing_a_loop` in `crates/playback/src/tests.rs`) build `Shared` without #1737's new fields.
- Added `output_latency: Default::default(), heard: Default::default()`, as #1737 does for every other fixture.

## Judgement to watch on Windows (no code change)

- `RecordingInLine` moves the playhead forward by whole loop rounds in the callback that starts recording, and drops the loop.
- #1737 stamps the record start from the next fill that plays (`record_begun`). That fill now outputs the moved playhead, so the stamp names the line position, not a loop round.
- Placement for a punch on the fly (`plan.pass` is None) passes `play_loop` to `placement_offset`. `record_start_heard` then folds the gap by the loop length.
- With the loop dropped at the punch, the stamp and the capture are in the same round, so the fold changes nothing while the take's offset is under half a round. That is the case here: a 2 s loop against a few ms of latency.
- The Windows `LP-INLINE` and `LP-NEWCLIPS` checks on In 3 confirm it.
