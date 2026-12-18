# Windows plan: #1768 named output paths after merging main (s0lidr0ck review 6411750619)

Hand this to the Windows peer when the user says so (not sent from this task).

## Branches (fork mtlcl410, new, no force; the PR branch `g01/named-outputs` is NOT pushed)
- `wintest/1768-merged-main` = `f277f959f710cd3c8e7e4cbe41b24457b2ebe991`: the PR branch candidate
  (`72815c8b0` + merge of main `4b6e9fa1a` + 5 commits).
- `wintest/1768-merged-main-with-1737` = `9b0b65d0bfbb0ebc4f40b9d0ae977e6f90a5d9b4`: TEST ONLY, the above + merge of
  #1737 `4667e8920` + build fixes (one `InputRing::clear`, `open_device` looks up its host, the new `Shared`/`Recording`
  fields in fixtures; `handle_transport`'s reset request in its own method for the complexity limit). The 1737 side's
  docs are not merged in it. Never for merging. Mac: clippy `-D warnings` clean; engine 770+63+273+3, mix 165+28+15+6
  (the stream racing test failed under load, passes alone), playback 212, ui-egui 1424 passed; only the known
  toolbar_keyboard_activation (and toolbar_fit) fail.

Commits on top of the merge `911858be1`:
1. `dec8dc280` Default on a session with no output paths makes `Out 1-2` at channel 0 first
2. `6f2acfb69` sends to the main mix or an output path wait like a track output there (`route_wait`, one delay line per send slot)
3. `ec27e94d8` I/O Setup: "Output path name: {name}" / "First channel: {name}"; a refusal is announced (assertive)
4. `7815db289` the pt-BR / zh-Hans rows this branch added are dropped (English only, rule 16)
5. `f277f959f` main's track-path tests fitted; `track.input` refuses an output path's name only where it would make a bus

## Mac results at f277f959 (UFX, Core Audio 48 kHz / 256)
H1 PASS (Out 4 -> In 6: 0.0777 on the path, nothing at channel 7, back again), H2 PASS (one onset with delay
compensation, 0.1555; off: two onsets 240 samples apart), H3 PASS with `SC_CUE_FIRST=1 SC_IN="In 5" SC_THRESH=0.004`
(the interface mixer copies main channel 2 to Out 3 on this rig). Logs: `~/sc-results4/reviews/s0lidr0ck/1768-mm/mac-f277f959/`.

## Test scope
Audio-path PR (the mix render changes: sends to paths now wait for delay compensation). Per the audio test matrix:
WASAPI + ASIO4ALL at the final head; Core Audio done on the Mac.
Note: WASAPI and ASIO open only the main mix's width, so every path here must fit within it (on the Model 12: channels 1-2).

## A. Build + tests (merged-main head)
```
git fetch fork wintest/1768-merged-main wintest/1768-merged-main-with-1737
git switch -C t1768mm fork/wintest/1768-merged-main
git rev-parse HEAD   # f277f959f710cd3c8e7e4cbe41b24457b2ebe991
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-engine -p soundcraft-playback -p soundcraft-mix
cargo test -p soundcraft-mix --lib -- sends_to_ delay_compensation      # the new timing tests: 2 + the existing ones
cargo test -p soundcraft-engine --lib -- setup_more track_paths
cargo test -p soundcraft-ui-egui --test it -- io_setup_names
cargo xtask ci
```
Known failures elsewhere: toolbar_keyboard_activation, toolbar_fit; flaky: strip_silence, the mix cueing test, and
`stream::tests::a_reader_racing_publications_always_finds_a_cached_block` under heavy load (failed once on the Mac while
other builds ran; passes alone).

## B. WASAPI (Model 12), merged-main head, unattended
1. Smoke as before (open, Apply x3, rate cycle, I/O path moved while playing).
2. Engine checks through the control port:
   - `setup.io {action: delete_output, name: "Out 1-2"}` is refused ("the main output path cannot be deleted").
   - `setup.io {action: create_output, name: "Main"}` is refused (reserved name); `mix.new_bus {name: "out 1-2"}` refused.
   - Default with no paths: save a session, set `"outputs": []` in the .scraft by hand, reopen, then
     `setup.io {action: default_outputs, channels: 2}` -> outputs `[Out 1-2 @0]` (on a 4-output device `[Out 1-2 @0, Out 3-4 @2]`).
   - `track.input {input: "In 1"}` with an output path named "In 1" works (hardware input), `track.input {input: "Phones"}`
     with an output path "Phones" is refused.
3. Send-to-path timing within the main width (the review's second case), loopback on the main mix:
   `SC_SYSTEM=WASAPI SC_OUT_DEV=... SC_IN_DEV=... SC_IN="In 3" SC_CUE_FIRST=1 python h1768.py <exe> <out> H3`
   (script: `~/sc-results4/reviews/s0lidr0ck/1768-mm/h1768.py`, copy it; it needs the audit tools `sclib.py` and
   `rec_procedures.py`). "Cue" is a mono path on channel 2 (shares the main path's channels), the master fader has a
   5 ms lookahead compressor. PASS: delay compensation on -> one onset per pulse; off -> two onsets about 240 samples apart.
   If the Model 12's WASAPI input does not carry the loopback, mark it INFO and do C3 instead.

## C. ASIO4ALL 48 kHz / 256 (with-1737 head, so the input records)
```
git switch -C t1768mm1737 fork/wintest/1768-merged-main-with-1737   # 9b0b65d0bfbb0ebc4f40b9d0ae977e6f90a5d9b4
cargo build --release -p soundcraft && cargo test -p soundcraft-mix --lib -- sends_to_
```
Check 25 PASS (Model 12) before claiming the Model 12. Then:
- C1 smoke as in B1 (open, Apply x3, driver switch, rate cycle; rate switch is #1749's).
- C2 routing within the main width: a mono path "Cue" on channel 2, a pulse track routed to it, recorded on the
  loopback input: pulses present; move the path to channel 1: they move with it (or leave the loopback channel).
- C3 send-to-path timing, H3 as in B3 with `SC_SYSTEM=ASIO`.
- C4 the aux case (H2) needs a path on a channel the loopback hears that the main mix does not use; on a 2-channel
  stream every path shares the main channels, so H2 only works with the main track silent: run
  `SC_PATH_FIRST=0 ... H2` (Phones on channels 1-2; every source's output is none) -> one onset with delay compensation,
  two (about 240 samples apart) without.

## D. Report
`E:\soundcraft2026\results\s0-1768\<wasapi|asio>\` + logs. Send back: heads, A counts, B/C PASS/FAIL per item, the
onset counts and gaps of B3/C3/C4.

---

# #1784 channel names after merging #1768's new head (s0lidr0ck review 6411750888)

Run after the #1768 sections above (same machine, same order). Not sent from this task.

## Branches (fork mtlcl410, new, no force; the PR branch `feat/channel-names` is NOT pushed)
- `wintest/1784-merged` = `97f4c7189be29173dfdd2693d76c4e25a9731971`: the PR branch candidate (`9c0937614` + `3cd2e6750`
  merge of #1768 `f277f959f` + `97f4c7189` comment wording).
- `wintest/1784-merged-with-1737` = `ebb6a4ea7afc18743f7e51378d4a60a594752665`: TEST ONLY, `wintest/1768-merged-main-with-1737`
  (`9b0b65d0b`) + merge of `97f4c7189` (one doc-comment conflict on `audio_device_command`). Never for merging. Mac: fmt and
  clippy `-D warnings` clean; engine 770+63+273+3, mix 166+28+15+6, playback 213, ui-egui pass except the known toolbar
  pair; `clap_e2e::rescanning_one_plugin_of_a_format_switched_off_is_refused` and the stream racing test failed under load
  and pass alone.

## Mac results at 97f4c718 (UFX, Core Audio 48 kHz / 256)
N1 30 output names once the device opens; N2 30 input names with nothing armed (no input stream); N3 the same with a track
armed; T1/T3 tooltip `In 15 (ADAT 1)` before / after the input opens; T2 `Cue (Phones 9-10)`; M1 Input menu `In 1 (Analog 1)` …;
M2 Output menu `Out 1-2 (Analog 1-2)`, `Cue (Phones 9-10)`. All PASS. Script and logs:
`~/sc-results4/reviews/s0lidr0ck/1784-mm/h1784.py`, `.../1784-mm/mac-97f4c718/`.

## Test scope
Not an audio-path change on Windows: names are read on Core Audio only, and nothing here touches the callback. Per the test
matrix: build + tests on Windows at the final head, plus a short WASAPI and ASIO4ALL check that nothing changed there (no
names, selectors and tooltips as before, opening is not slowed).

## E. Build + tests (merged head)
```
git fetch fork wintest/1784-merged wintest/1784-merged-with-1737
git switch -C t1784mm fork/wintest/1784-merged
git rev-parse HEAD   # 97f4c7189be29173dfdd2693d76c4e25a9731971
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-engine -p soundcraft-playback -p soundcraft-mix -p soundcraft-ui-egui
cargo test -p soundcraft-playback --lib -- channel_names_are_read_only_where_the_system_gives_them
cargo test -p soundcraft-ui-egui --lib -- the_interfaces_channel_names the_selector_keeps_the_path_name
cargo xtask ci
```
Known failures: toolbar_keyboard_activation, toolbar_fit; under load: plugin_manager engine_warnings / status-line tests,
the stream racing test, clap_e2e rescanning (re-run alone).

## F. WASAPI (Model 12), merged head
1. Smoke as in B1 (open, Apply x3, rate cycle).
2. `ui.audio_device {}`: `output_channel_names` and `input_channel_names` are both `[]`.
3. Mix window, a mono track on `In 1` and output `Out 1-2`: hover each selector -> tooltip "Input" / "Output"; the Input
   menu lists `In 1`, `In 2` … with no names in brackets. Hover timing as before (120 pointer moves over 4 strips: median
   round trip about 66-71 ms, no frame over about 22 ms).

## G. ASIO4ALL 48 kHz / 256 (with-1737 head, so the input records)
```
git switch -C t1784mm1737 fork/wintest/1784-merged-with-1737   # ebb6a4ea7afc18743f7e51378d4a60a594752665
cargo build --release -p soundcraft
```
Check 25 PASS (Model 12) before claiming the Model 12. Then: G1 smoke as in C1; G2 as F2/F3 on ASIO (no names, tooltips
"Input"/"Output"); G3 arm a track on the loopback input and record 3 s: the take has signal (the input path still opens
with the names step skipped on ASIO).

## H. Report
`E:\soundcraft2026\results\s0-1784\<wasapi|asio>\` + logs. Send back: heads, E counts, F/G PASS/FAIL per item, hover timing.
