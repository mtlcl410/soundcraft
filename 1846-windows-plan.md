# Windows plan: #1846 (MIDI Thru) after merging #1843's head (2026-12-19)

Hand this to the Windows peer when the user queues it (not sent from this task).

## Branch (fork mtlcl410; the PR branch `feat/midi-thru` is NOT pushed yet, still `ee5ed37d`)
- `wintest/1846-merged-1843` = `b4e740ed52defda22cfd32c1471e7e9f806cb656`:
  `ee5ed37d` (old #1846 head) + merge of #1843's head `617351d0` (which itself merged main `22ee9fef`).
- Merge fixes to look at: `crates/playback/src/track_midi.rs` (the reopen quieting `quiet()` and the releases of
  tracks that left now carry #1843's lead-in deadline; the arrived-track chase uses #1843's ordered `chase`);
  `crates/engine/src/io/midi_take.rs` (three tests from main call `midi_take_sequence` with the new `None` argument).

## Mac results at b4e740ed (for comparison)
- fmt ok; `cargo clippy --workspace --all-targets -D warnings` clean.
- Tests (playback, engine, mix, ui-egui): 1859 passed, 2 failed: `toolbar_keyboard_activation...` (known) and
  `localization::tests::every_localized_source_string_has_a_zh_hans_entry` (main's folder strings, "{} folder" etc.,
  have no zh-Hans entry; already so on #1843's head, not from #1846).
- IAC smoke (`~/sc-results4/g02-midi-thru/merge-1843/thru_iac_smoke.py`, run2): idle track silent; armed: note, CC1,
  Note-Off re-channelled 1 -> 3; a note held across Play/Stop gets one Note-Off and the key's release sends nothing;
  locate (RTZ) while holding, then Stop: no stuck note; disarmed: silent; input-monitored: thru'd. Latency max 82 µs.

## Test scope
MIDI-path PR: Windows build + the four crates' tests + a WinMM MIDI Thru smoke with virtual ports, audio on WASAPI.
No ASIO run needed (no audio-path change in the merge).

## A. Build + tests
```
git fetch fork wintest/1846-merged-1843
git switch -C t1846m fork/wintest/1846-merged-1843
git log -1 --format=%H        # b4e740ed52defda22cfd32c1471e7e9f806cb656
set CARGO_TARGET_DIR=<private dir for this head>
cargo fmt --all --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
cargo test -p soundcraft-playback -- thru track_midi sync_output midi
```
Known failures: toolbar_keyboard_activation, toolbar_fit, the zh-Hans catalog test above. Earlier Windows-only lints
(`autosave.rs unused_mut`, `io.rs scratch`) were fixed on main; report any that remain and whether they fail on
#1843's head `617351d0` too.

## B. WASAPI + WinMM MIDI Thru smoke (virtual ports)
Rig as in `g02-midi-thru/windows-report.md`: two teVirtualMIDI ports created BEFORE SoundCraft starts (ports created
while it runs deliver no input to WinMM clients): KB (scripted keyboard) and SYN (logs every byte, no echo).
Audio: WASAPI shared 48 kHz (Model 12 or the default device).
Track "Ext": MIDI, input `MIDI:*:KB`, output `MIDI:3:SYN`.
1. Not armed: 1 note on KB -> nothing on SYN.
2. Armed: note 62 on, CC1 20, note off on ch 1 -> `92 3E ..`, `B2 01 14`, `82 3E ..` on SYN.
3. Hold a note, Play 1 s, Stop -> exactly one Note-Off on SYN; the key's release afterwards sends nothing.
4. Play, hold a note, RTZ while playing, release, Stop -> every Note-On on SYN has its Note-Off.
5. Disarmed -> nothing; Input Monitoring on (Shift+I / `mix.input_monitor`) -> the note thrus on ch 3.
6. A clip on "Ext" playing to SYN while armed: clip notes and thru both arrive, no doubles; Stop ends all.
7. `ui.inspect` `midi_output_status.thru`: sent count matches, `echoes_dropped` 0, p50 <= p95 <= max.
8. App log: no new WARN/ERROR beyond the startup "app catalog defines ..." lines.
The Mac script `thru_iac_smoke.py` can be adapted: replace the IAC output with KB and the virtual sink with a reader on
SYN.

## Report
PASS/FAIL per step with the SYN byte log, test totals, and the head tested. Then the user decides on pushing
`b4e740ed` to `feat/midi-thru`.
