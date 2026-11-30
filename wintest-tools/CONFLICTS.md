# wintest/asio-1936: conflicts (TEST ONLY, never published)

Head = #1936 Count Off `count-off` 43564242 + `git merge e58a5b1b` (#1737).
No merge of `main` was needed: both sides contain main's #1872.

## Textual conflicts

1. `crates/ui-egui/src/app/audio.rs`: `apply_audio_config`, `reopen_audio`, `reconnect_audio`.
   - #1737 replaces main's #1872 `reopen()` (close first on ASIO only) with `reopen_audio()`. `reopen_audio()` always closes both streams first, then opens them input first through `open_audio_devices`.
   - #1936 added four resets there: `lost_output`, `lost_input`, `record_ready_lost`, `countoff_lost`.
   - Resolution: #1737's `reopen_audio()`, with #1936's four resets inside it. Both Apply and Reconnect go through it.
   - #1872's ASIO close-first behaviour is kept, because `reopen_audio()` closes first on every host. Its `reopen_tests` go with #1737.
2. `crates/ui-egui/src/app/playback.rs`:
   - Imports: both kept (`CountOff`, `TakeTail`).
   - `start_play`: #1936 split it into `start_play_counted`. #1737's `settle_take_tail()` now runs at the top of `start_play_counted`, after #1936's Record Ready and loss resets.
   - `start_recording`: #1936's version, which handles Record Ready and `from`. #1737's `settle_take_tail()` runs right after `leave_record_ready()`.
   - Session reset: #1936's `sim_countoff = 0; end_countoff();`, then #1737's capture handling. The capture is finished and the input stream stays open.
   - `TransportRequest::Record`: #1936's `record(false)` / `RecordReady => record(true)`. Its `record()` already has the QuickPunch punch-out and the count-off punch-out (`finish_pass`).
   - `PassStart` (#1936) and `punch_tail` (#1737): both kept.
3. `crates/playback/src/tests.rs`: resolved by git rerere from an earlier local merge of these two branches.
   - Every fixture gets `countoff_left` (#1936) and `output_latency`/`heard` (#1737). #1737's `Cmd::Play` gets `countoff: None`.
   - The replay also brought the test `a_counted_off_pass_is_heard_from_its_start_when_the_count_off_ends`. It checks that the pass stamp comes from the first fill after the count-off, not from the clicks.
   - That test is in neither parent. It is kept because it guards the placement on this merge, and it passes.
4. `crates/ui-egui/src/i18n/zh-hans.tsv`: both sides' rows kept.

## Judgement: `finish_pass(discarded)` and #1737's take tail

- git auto-merged #1736/#1737's split of `finish_recording` into `finish_pass` → (`take_tail`) → `complete_take`. That left #1936's `keep`/`discarded` (Record again or Stop during the count-off) out of `complete_take`, and the merge did not build.
- Resolution:
  - `complete_take(midi_pass, play_loop, discarded)` takes the `discarded` text and computes `keep` itself.
  - A discarded pass never waits for a punch tail: its takes are deleted anyway.
  - A tail finished later (`poll_take_tail`, `settle_take_tail`) is never a discarded pass, so it passes `None`.
- #1936's behaviour is unchanged: nothing is recorded, no undo step, the status says why, and playback goes on.

## Clippy fix

- After the merge, `handle_transport` was at cognitive complexity 31/30 in the 1937 head; the same code is in this head.
- #1737's capture handling in the session-reset branch moved into `fn drop_old_capture(&mut self)`, unchanged.
- `cargo fmt` also reordered the two `use` lines.

## Judgement: Count Off × #1737 heard stamps (integration change)

- During a count-off the transport stands at `from` while the device keeps calling back. #1737's `stamp_heard` therefore stamped the pass start (and the record start) at the first count-off callback, about 4 s (2 bars at 120 bpm) before `from` is really heard. The take would be placed without device timing (offset over a second) or wrong.
- The rerere-carried test `a_counted_off_pass_is_heard_from_its_start_when_the_count_off_ends` failed on the plain merge for exactly this.
- Fix in `crates/playback/src/callback.rs` `stamp_heard`: return early while `self.countoff` is set, so `pass_started` and `record_begun` wait for the first fill after the count-off. The test passes, and playback lib is 150/150.
