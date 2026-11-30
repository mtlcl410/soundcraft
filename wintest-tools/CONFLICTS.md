# wintest/asio-1963: conflicts (TEST ONLY, never published)

Head = #1963 WASAPI Exclusive `feat/wasapi-exclusive` 7beb8952 (the PR head after the text-only commit "Say WASAPI Exclusive latency depends on the driver"; first built on 5c358dd9, rebuilt on 7beb8952 with the same resolution) + `git merge e58a5b1b` (#1737).
#1963 is on a newer `main` (35dcf1d4) than #1737 (7a563aca). The merge brings #1737 only; no separate `main` merge was needed.

## Textual conflicts

1. `crates/playback/Cargo.toml`: both target sections kept. Windows gets `soundcraft-wasapi-host` (#1963); macOS gets `coreaudio-rs` (#1737).
2. `crates/playback/src/lib.rs` (`Player::open`): #1963's exclusive branch first. It returns `wasapi::open_player` when Exclusive applies.
   - After it comes `open_device(want, want_ch, cfg, found)` with #1737's `found` device.
   - `found` is only set on ASIO and Core Audio (input-first hosts), so it never meets the exclusive branch.
3. `crates/playback/src/record.rs`:
   - `Shared`: #1963's `frames`, `silent_packets` and `silent_takes`, plus #1737's capture-time fields.
   - The cpal input callback follows #1737: it latches the take's first capture time, then captures. It also counts `frames`, as #1963's `take_block` did.
   - `take_block` is now used only by the WASAPI Exclusive stream. It is marked `allow(dead_code)` off Windows.
   - `open_on`: #1963's host, exclusive and `chosen_device`, with #1737's `found` device used first when given.
   - Both sides' new `Recorder` methods are kept.
4. `crates/ui-egui/src/app/audio.rs`:
   - #1737's `reopen_audio()`, with #1963's resets (`input_error`, `record_loss`) and `note_open_error(&player)`.
   - #1963's `reopen()` and `one_driver_per_process()` go, as #1737 removes them. `reopen_audio()` always closes the old streams first, which also frees a device held in exclusive mode.
   - #1963's `exclusive_input_config` is kept.
   - #1963's `reopen_tests` go with `reopen()`, including `in_wasapi_exclusive_mode_every_apply_and_reconnect_finds_the_device`. Close-first now holds on every host.
5. `crates/ui-egui/src/app/playback.rs` (session reset): #1737's version, which finishes the capture and keeps the input open. #1963's `input_error = None` replaces `recorder_failed = false`, because #1963 renamed the field.
6. `crates/ui-egui/src/panels/windows.rs`:
   - Playback Engine grid: both rows kept (#1963's shared-format warning, then #1737's Latency and Record offset).
   - `ui.audio_device`: the reply carries both sides' keys (`input`, `latency`, `record_offset`), and the doc comment says so.
7. `crates/ui-egui/src/i18n/zh-hans.tsv`: both sides' rows kept.
8. `docs/gaps.md`, `docs/hardware-parity.md`: the PR's text kept. Docs are not tested on this head.

## Judgement to watch

- The WASAPI Exclusive input (`soundcraft-wasapi-host`) has no capture-time latch. A take recorded in Exclusive mode is therefore placed by the record offset only, as #1737 does when no device timing is known; the log says "recording placed without device timing".
- That only matters for WASAPI Exclusive placement. The ASIO4ALL run on this head (`wasapi_mode` exclusive is ignored on ASIO) uses the cpal path, which has the latch.
