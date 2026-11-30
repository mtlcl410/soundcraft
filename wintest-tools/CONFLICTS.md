# wintest/asio-1737-1775: conflicts and judgement calls (TEST ONLY, never published)

Head = #1737 `e58a5b1b` (fork `work/g01-monitor`) + `git merge a387ced2` (fork `wintest/1775-apply-reset` = #1775 `115b74c7` + the approved "a user's Apply/Reconnect clears the reset reopen guard" follow-up), then one commit that only adds log lines for the Windows gate.

| Commit | What |
|---|---|
| `6307d503` | the merge |
| `02e2f4e2` | TEST ONLY: log each device reset reopen and how the devices reopened |
| `4768f12d` | merge fix: zh-Hans entries for #1775's status strings |

**main was not merged.** Merge base is `7391fc74`. #1737 already carries main up to `7a563aca` (with #1872 and the newer `Fault` health counters); #1775's base is older. The merge builds and passes as is, so no main merge was needed.

## Goal of the resolution: one reopen path

`SoundApp::reopen_audio()` (#1737's: close both streams, then `Player::with_input`, input first where `devices::open_in_order` allows) is the only path that reopens the devices. All of these go through it:

- Apply (`apply_audio_config`): clears #1775's guard (`auto_reopened = None`, a387ced2), stops the transport, settles the take tail, reopens.
- Reconnect (`reconnect_audio`): clears the guard, then `reopen_devices`.
- #1775's automatic reopen after a device reset: `reopen_after_reset` sets `reopen_pending` unless another automatic reopen happened within `AUTO_REOPEN_GAP` (10 s); `watch_output` runs `reopen_devices` on the next frame.

A reset on **either** stream reaches the same place:

- output: cpal `StreamInvalidated` → `Fault::note_stream_error` sets `reset` then `gone` → `OutputTrouble::Reset` → `reopen_after_reset`;
- input: cpal `StreamInvalidated` → `record.rs` error callback stores `RESET` → `Trouble::Reset` → `watch_input` → `input_trouble` → `reopen_after_reset`.

cpal 0.18.2's ASIO host (`host/asio/stream.rs`, `add_event_callback`) registers one driver-event callback per stream, so ASIO4ALL's `kAsioResetRequest` reaches whichever stream is past its `Starting` state; overnight on #1737 alone it was the input. Both are covered.

## Textual conflicts

1. `crates/playback/src/stream.rs`, `build_output`.
   - #1775 made `build_output` generic: a `begin(frames)` closure and a `render(data, channels)` closure instead of an owned `AudioState`, so its ASIO idle recovery can render a shared `Arc<Mutex<AudioState>>`.
   - #1737 writes `state.callback_at`, `state.playback_clock` and `state.chunk_offset` in the callback (record and heard stamps).
   - Resolution: #1775's generic shape; `render` now also gets a `Cycle { at, playback_clock, chunk_offset }` built in the callback exactly as #1737 did, and `AudioState::fill_cycle` sets #1737's three fields then calls `fill`. Both the normal stream and #1775's `asio_recovery::native::Recovery` render through `fill_cycle`, so stamps also work after an idle ASIO rebuild.
   - #1737's `output_latency.observe(...)` per callback, `note_callback` health and `output_latency.lose()` on a lost stream are kept; #1775's `asio_frames` count and `begin(...)` are kept.
2. `stream.rs` / `callback.rs`, the error callback.
   - main (in #1737) moved "lost stream" into `Fault::note_stream_error`; #1775 stored `reset` then `gone` (Release) inline.
   - Resolution: `note_stream_error` now does #1775's two stores (reset first, `gone` with Release) and keeps main's xrun count; `Fault::trouble` (auto-merged, #1775's) reads `gone` with Acquire.
3. `crates/playback/src/record.rs`, the input error callback: both kept (#1775's `RESET`/`GONE` code and #1737's `input_latency.lose()`).
4. `record.rs`, opening the input.
   - #1737: `open_with` → `open_on(audio, found)` (device found before either stream opened).
   - #1775: `open_with` → `open_on_device(device, audio, shared_output)` (ASIO capture on the output's device at its rate and buffer).
   - Resolution: `open_with` → `open_on(audio, None)`; `open_on` finds the device (or takes `found`) and calls `open_on_device(.., None)`. `Player::open_input` (#1775, lazy open on the shared ASIO device) is unchanged.
5. `crates/playback/src/lib.rs`, imports: `build_output` no longer imported (now inside `build_format`), `running_buffer` (main) kept.
6. `crates/ui-egui/src/app/audio.rs`:
   - `apply_audio_config`: #1775's body (guard cleared, transport stopped, `reopen_audio`) with #1737's `settle_take_tail` first (auto-merged).
   - `reopen_audio`: merged into one function, see "Judgement calls".
   - `open_audio_devices` / `set_audio_input` (#1737, used at startup by `apps/soundcraft/src/main.rs`): kept.
   - `watch_input`: #1775's match (Reset → `reopen_after_reset`) with #1737's `settle_take_tail` before the recorder is dropped in the Device case. The match moved into `input_trouble(trouble, recording)` so a test can drive it.
   - `reopen_devices` (#1775's Reconnect body): `settle_take_tail` (#1737's Reconnect did it) then `reopen_audio`; editor closing moved into `reopen_audio`.
   - #1737 had deleted main's `reopen()` / `one_driver_per_process()` and their `reopen_tests` (#1872); they stay deleted. #1737's `reopen_audio` closes first on every system, which covers #1872's ASIO case.
   - A part of #1737's side of the last hunk was the meter-ageing code (`METER_STALE_SECS`, `age_meters`, from main); git put it inside the conflict. Restored verbatim.

Auto-merged without conflict and checked: `callback.rs` (`Fault` has #1775's `reset`/`asio_frames` and main's health counters), `devices.rs` (#1775's I24 format and `stream_reset`; #1737's `open_in_order`), `tests.rs`, `app.rs`, `lib.rs` (`SoundApp` fields), locales, `docs/gaps.md`.

## Semantic conflict found by `cargo xtask ci`

- main's Simplified Chinese catalog (#783, carried by #1737) postdates #1775's base. #1775's eight new status strings ("asked to be reopened", "SoundCraft reopens it in a moment.", "SoundCraft reopened it.", "SoundCraft reopens it when it is back.", "is available again", "stopped providing audio at its configured rate", "Audio input: {what}. {then}", "Recording stopped: {what}. The take is kept up to there. {then}") had no zh-Hans entry, so `every_localized_source_string_has_a_zh_hans_entry` failed.
- Fixed in `4768f12d`: rows added to `crates/ui-egui/src/i18n/zh-hans.tsv`, and `locales/zh-Hans/mod.rs` regenerated with `docs/i18n/tools/gen_zh_hans_locale.py`. #1775 itself will need the same once it merges main.

## Judgement calls

1. **`reopen_audio` contents.** From #1737: the old player is dropped, then the old recorder, then `Player::with_input` opens input first; the new recorder is adopted. From #1775: `capture_plugin_states()` first (keeps what open plugin editors changed), `reopen_pending = None` (an explicit open replaces a pending automatic one), `p.stop()` + `close_editors()` on the main thread, and `locate(at)` on the new player. Transport position is taken in `reopen_audio`, after Apply's stop, as #1775 did.
2. **Take tail on a reset.** #1737 settles a punch's tail (`settle_take_tail`) before the input is dropped. Added the same call in `reopen_after_reset` (the input or output reset while a take was in its tail) and in the `ClockTooSlow` branch, before `recorder = None`. On a dead input it waits at most the remaining tail and keeps what arrived.
3. **The lazy input path stays #1775's.** `ensure_input` uses `Player::open_input` (ASIO: capture on the output's own device at its rate/buffer; else `Recorder::open_with`), and on a failed shared capture rebuilds the output alone (`Player::with_config`, `recorder_failed = true`). It runs only when the input-first open did not give a recorder (WASAPI, two devices, or the input refused at open).
4. **#1775's idle ASIO recovery is kept as is** (`Player::recover_idle_asio`: an idle, persistently slow ASIO clock or a device that went away is rebuilt output-only inside the player every 3 s; the input then reattaches lazily, output first). It is not a reset reopen and needs the player-held retry loop, so it was not routed through `reopen_audio`. Input-first does not hold after such a recovery. Only reached after USB mode changes or unplugs, not in this gate.
5. **Repaint on a pending reopen** (new, 4 lines in `app.rs`): `reopen_pending` asks for an immediate frame. Otherwise an idle app could take up to 1 s (the idle repaint) to run the reopen. Not in either PR.
6. **Diagnostic log lines** (TEST ONLY commit `02e2f4e2`): `audio device reset: … reopening the devices on the next frame` (info) or `… left to the user …` (warn) in `reopen_after_reset`, and `audio devices opened: output X (silent b), input opened first, with the output | opens on the next record or monitor` in `reopen_audio`. The Windows gate reads them.
7. Doc comment on `reopen_after_reset`: a387ced2 said "ASIO4ALL asks for a reset about 500 ms after an Apply" (output first). With input first it came about 95 ms after the open, on the input; the comment now says "shortly after an Apply (on the input stream when the input opened first)". Tests' own comments left as written.

## New test

`app::audio::reset_tests::a_reset_on_the_input_stream_reopens_the_devices_without_the_user`:

- `Trouble::Reset` on the input alone → `reopen_pending`, input closed and `recorder_failed`, status "Audio input: … SoundCraft reopens it in a moment.";
- next `watch_output` → reopened through `reopen_audio` (player present, `recorder_failed` false, status from `reset_reopen_status`);
- a second input reset inside the guard → left to the user; after an Apply → reopened again.

"Input first" itself is not asserted at the UI level (a test cannot open a real ASIO device). It rests on #1737's `devices::open_in_order` tests (`the_input_opens_first_only_on_the_output_device`, `the_output_opens_on_the_device_found_before_the_input_opened`), and `reopen_audio` has no other open path.

## Open risk the Windows gate answers

- If ASIO4ALL also asks for a reset after **the automatic reopen** (the reopen is again input first), that second reset falls inside the 10 s guard and is left to the user ("Use Reconnect…" plus a WARN log line `left to the user`). The gate shows it directly. Until that run, we do not know whether ASIO4ALL resets after every input-first open or only after the first open of the process / an Apply.
- The Mac monitor round trip after an identical Apply (#1737's own regression, the input ring backlog) is not fixed here. See the Mac results.
