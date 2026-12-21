# Windows plan: MintTee 12-21 merge-main round, #1717 / #1634 / #1763 (2026-12-22)

Queue position: END of the Windows queue (after everything already queued).
TEST branches only (fork mtlcl410); nothing goes to a PR branch and nothing is posted. Private
`CARGO_TARGET_DIR` per head, never shared; `CARGO_BUILD_JOBS=4`, `RUST_TEST_THREADS=2`. Clean the private
targets afterwards. Report each head as it finishes.

## Heads
| PR | fork branch | SHA | what it is | drivers |
|---|---|---|---|---|
| #1717 | `wintest/1717-mt` | `9b91e0087` | PR head `3e1114190` + merge of main `4054f9c14` + PlayFrom uses `Player::play`'s bool (+ test) + English-only strings (pt-BR rows dropped, rule 16) + test-player build fix | WASAPI (Model 12) hands-on; ASIO4ALL automated |
| #1634 | `wintest/1634-mt` | `c355258ee` | PR head `9ba33ab02` + merge of main `4054f9c14` + status when the output restore after a failed shared capture also fails (+ test; reopen through `with_generations`) + English-only label | ASIO4ALL v2 (Model 12 profile) hands-on; Model Mixer ASIO if ASIO4ALL is not 24-bit |
| #1763 | `wintest/1763-mt` | `bb92556fa` | PR head `e4e62be03` + merge of main `4054f9c14` + zh-Hans rows | build + tests only |

No `-with-1737` head: #1634 itself records on ASIO4ALL (input shares the open ASIO device; measured at
`9ba33ab0`), and #1737 still conflicts heavily with current main in `record.rs`/`audio.rs`. #1717 does not
touch input opening.

## A. Build + tests (each head)
```
git fetch fork wintest/1717-mt wintest/1634-mt wintest/1763-mt
git switch -C t1717mt fork/wintest/1717-mt ; git log -1 --format=%H      # 9b91e0087...
set CARGO_TARGET_DIR=<private per head> & set CARGO_BUILD_JOBS=4 & set RUST_TEST_THREADS=2
cargo fmt --all --check
cargo build --release -p soundcraft --features asio
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --features soundcraft-playback/asio -- -D warnings     (#1634 only)
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-ui-egui
cargo test -p soundcraft-playback --features asio                                              (#1634 only)
```
Targeted:
- #1717: `cargo test -p soundcraft-ui-egui --lib -- play_from_while_playing refused_as_a_record record_is_refused a_refusal_leaves stall`
- #1634: `cargo test -p soundcraft-ui-egui --lib -- shared_capture restore_also_fails under_asio` and
  `cargo test -p soundcraft-playback -- packed i24 shared_asio standalone_capture`
- #1763: `cargo test -p soundcraft-ui-egui --test it -- midi_inputs` and `cargo test -p soundcraft-ui-egui --lib -- localization`
  (the `source_strings_without_a_translation_are_reported` output must not list any MIDI inputs string for pt-BR or zh-Hans).

Known failures on main (Mac too): `toolbar_keyboard_activation_changes_tools...`, `toolbar_fit::every_section_fits...`;
flaky under load: `strip_silence`, `plugin_manager`, `agents::tests` token-file tests. Anything else: check plain main
`4054f9c14` before reporting it as ours.

## B. #1717 on WASAPI (Model 12, 48 kHz / 480), hands-on
One mono audio track `cap` on In 1, record-armed for B2.
- B1 Unplug while playing: Play 2 s, unplug the Model 12 USB. Expect the loss on the status line and the transport
  stopped. Then `transport.play`: `"playing": false`, position unchanged for 1 s, status starts
  `Cannot play: “…” is not running. Use Reconnect audio device in Setup › Playback Engine.`
- B2 Record on the lost output: arm `cap`, `transport.record` -> `Cannot record: …`, no record pass, no take file in the
  session's audio folder; then `transport.play` -> still `Cannot record: …`; `transport.stop`, `transport.play` ->
  `Cannot play: …`.
- B3 Play-from while playing as the output goes (NEW, the changed branch): replug, Reconnect, Play from 0. Then
  unplug and, in the same second, send `transport.play {"from": 48000}` ten times 100 ms apart (control port). Expect
  the transport to end stopped (`playing: false`), the position not advancing over the next second, and either the
  loss message or `Cannot play: …` on the status line (whichever side noticed first; report which, and every reply's
  `playing`). Repeat x3. Never a transport left `playing: true` at a position that does not move.
- B4 Recovery: replug, Reconnect audio device: the refusal leaves the status line, Play advances, a 5 s take on `cap`
  records (WASAPI input is silent: the clip's presence and length are what count).
- B5 Same B1/B3 at the start of a recording: arm `cap`, Record, unplug 2 s into the pass, then the B3 burst:
  the pass ends (take kept up to the loss), status `Cannot record: …` or the loss message; no second pass starts.
Report every status line verbatim, `audio.health` after each block, WARN/ERROR lines from the app log.

## C. #1717 on ASIO4ALL (Model 12 profile, 48 kHz / 256), automated
The usual automated suite (checks 1-3, 16, 17, 24) on `wintest/1717-mt` vs plain main `4054f9c14`: same results
expected. ASIO4ALL reports no error on unplug, so there is no lost stream to refuse on (known limit in the PR body).

## D. #1634 on ASIO4ALL v2 (Model 12 profile, 48 kHz / 256), hands-on
Restore p5 first; short level check on the loop input (cable from Model 12 out -> In 3); if the loop is not on In 3,
report and run no D cases. c25 after.
- D0 Report the app log line `audio device: … @ 48000 Hz, N ch, <format>, buffer 256`. If `<format>` is not `i24`,
  also run D2-D4 on Model Mixer ASIO (native, which offers packed 24-bit) at 48 kHz / 256.
- D1 Input default under ASIO: Setup › Playback Engine, audio system ASIO: the Input device's Default entry reads
  `Default (same as output)` (screenshot + accessibility tree).
- D2 Record: one mono track `cap` on In 3, armed, 10 s take: one clip, 480000 samples (+/- one buffer), WAV written.
- D3 Known-tone level check (packed-24 conversion scale): track `src` with `audiosuite.process
  {"process":"signal_generator","params":{"freq":1000.0,"level":-20.0}}` over 0-4 s; `src` -> Main (Out 1-2 to the
  loop). Record `cap` from In 3 for 5 s. Then regenerate at `level` -40.0 and record again; then -1.0.
  From each take (1-3.5 s window): RMS dBFS, peak dBFS, frequency from zero crossings.
  Expect: 1000 Hz +/- 1 Hz; the -20 and -40 takes differ by 20.0 dB +/- 0.3 (scale is linear: no 8-bit shift or
  sign error); the -1 take has no sample-to-sample jump larger than 2x the sine's largest step (no positive-peak wrap)
  and a peak below 0 dBFS. Report the three levels and the analog loop gain (take level - source level).
- D4 Monitoring: input monitor on `cap`, play `src` at -20: the meter on `cap` reads about the D3 take level; no
  crackle (listen) and `audio.health` shows no xruns over 10 s.
- D5 Shared-capture failure, only if it can be provoked without system changes: choose an input on another ASIO
  driver while ASIO4ALL is open -> `No audio input: no audio input device` (expected, one driver per process; output
  keeps playing). The output-restore path itself is covered by the new unit test; report if you find a way to make
  the shared capture fail on hardware (not required).
- D6 Reset request: about 0.5 s after the ASIO4ALL output opens the driver may ask for a reset ("… is unavailable …
  use Reconnect", known, #1775 handles it): note whether it happens and that the take still records.
Report `audio.health` per block and WARN/ERROR lines.

## E. #1763
A only (no hardware). Optionally one screenshot of Setup › Playback Engine in zh-Hans and pt-BR with the Model 12
MIDI port listed (Appearance › Language), with the accessibility tree.

## Report
Per head: SHA, build/clippy/test counts (+ known failures), each case PASS/FAIL with the values above.
