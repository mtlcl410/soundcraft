# Windows plan: #1937 Wait for Note after merging main (s0lidr0ck review 6410747260)

Do not message the Windows peer before 01:30. Hand this over then.

## Branches (fork mtlcl410, new, no force)
- `wintest/1937-merged-main` = `fdc376ad2`: the PR branch candidate (`wait-for-note` f8cb52b0a + merge of main f41069a70 + 5 commits). The PR branch itself is NOT pushed.
- `wintest/1937-merged-main-with-1737` = `9e8a235a0`: TEST ONLY, the above + merge of #1737 `4667e8920` (+ `PlayFromEvent` sets `pass_started`, loop passes timed at `plan.start + loop_lead`, as in the earlier with-1737 heads) + fixture build fixes. Never for merging. Mac: clippy clean; playback/engine/mix 1479 pass; ui-egui 1372 pass, only the known toolbar_keyboard_activation and toolbar_fit fail.

Commits on top of the merge (`125539576`):
1. `0d9f5b725` comments/docs/tests reworded, no guide page numbers or quotes (rule 23)
2. `4c0d96fb3` pt-BR and zh-Hans rows dropped (rule 16)
3. `0c177e295` `Cmd::PlayFromEvent` fits main's MIDI capture: playhead = from + time since the note + output latency; `heard_from = from`; `midi_reach` reset, then moved to the last held event; new test `wait_for_note_places_the_first_live_events_after_the_held_ones_with_an_output_latency`
4. `e5f4c886a` waiting repaint: 1/60 s, 5 ms only when an audio track is also record-enabled
5. `fdc376ad2` `handle_transport` complexity (merge-induced): `transport.play {from}` moved to `play_from`

## Test scope
Audio-path PR (MIDI capture timing + audio take start). Per the audio test matrix: WASAPI + ASIO4ALL at the final head; Core Audio done on the Mac.
Note: WASAPI reports no output latency on main (`OutputLatency::report_of` drops it), so on WASAPI the lag is 0 and behaviour equals the old head. ASIO4ALL reports one: that is the run that exercises the new code.

## A. Build + tests (merged-main head)
```
git fetch fork wintest/1937-merged-main
git switch -C t1937mm fork/wintest/1937-merged-main
git log -1 --format=%H   # fdc376ad2... (full SHA via git ls-remote)
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-playback --lib -- wait          # 10 pass (Mac 10)
cargo test -p soundcraft-ui-egui --test it -- wait_for_note record_ready
cargo xtask ci
```
Known failures elsewhere: toolbar_keyboard_activation, toolbar_fit, the mix cueing flake.

## B. WASAPI (Model 12) + WinMM loopMIDI `KB`, unattended
#1828 W-1..W-10 as in `~/sc-results4/pt4/1828/WINDOWS-STEPS.md` (fresh config, update check blocked by the dead proxy). Record per step; W-2 first-note tick and later-note errors (ms). Expect as before: tick 0, errors 0 to -1 ms.
Burst (as round 4 W-R4-3): note-on, 2000 CC1, note-off at once after Record: all 2000 CC1, note 60 at tick 0 ending at its note-off, no "MIDI input was dropped".

## C. ASIO4ALL 48 kHz / 256 (with-1737 head, so the input records)
```
git switch -C t1937mm1737 fork/wintest/1937-merged-main-with-1737   # 9e8a235a0...
cargo build --release -p soundcraft && cargo test -p soundcraft-playback --lib -- wait
```
Check 25 PASS (Model 12) before claiming the Model 12. Then:
- C1 W-1..W-10 MIDI parts + W-2 errors. NEW expectation: the first note still at tick 0, the rest within 10 ms; output latency now moves the playhead start, so `transport.status.position` just after the note is about `from + delay + output latency` (record it, and `audio.health`/Playback Engine output latency).
- C2 held vs live run: 40 notes every 10 ms from the note that starts the pass (loopMIDI). PASS: all 40 in order, every note within 3 ms of its time from the first; no step of about the output latency between note k and k+1 (that is the failure the review describes).
- C3 burst as in B.
- C4 audio + MIDI pass by a note (Gtr armed, Model 12 input): "Recorded 2 clip(s)"; the audio clip starts after the MIDI clip by about delay + output latency (record both starts).
- C5 Loop Record by a note vs by Play (pulse alignment W15) only if a loopback is available; else INFO.

## D. Report
`E:\soundcraft2026\results\s0-1937\<wasapi|asio>\steps.txt` + counts. Send back: heads, A counts, B/C PASS/FAIL per item, C1 output latency reading.

## What the second PR to land needs (#1936 Count Off vs #1937 Wait for Note)
Both change `Recorder::arm`/`write_takes` and the `Cmd::Play`/`Stop`/`Locate` arms. Not touched here (another agent owns #1936).
- `Recorder`: #1937 adds `arm(.., lead_later)` + `Recorder::lead` (silence at the take start, `Shared::lead`, `LEAD_PENDING`); #1936 adds `arm_after(.., skip)` (drops `skip` input frames first) and `write_takes(.., skip)`. Fold into one: `write_takes(shared, takes, channels, skip)` that first waits for the lead (`LEAD_PENDING`), writes the silence, then drops `skip` frames. A pass never has both (the options exclude each other), so lead > 0 implies skip == 0; keep a debug assert or a comment.
- `Cmd::Play`: #1936 adds a `countoff` field; #1937 adds `Cmd::PlayFromEvent` and clears `midi_held`/`midi_held_lost` in Play/Stop/Locate. Keep both: `PlayFromEvent` has no count-off (`countoff = None`, `record_floor = Samples::MIN`, `publish_countoff()`), and its `heard_from`/`midi_reach`/output-latency start stays as in `0c177e295`.
- `Cmd::Locate`/`Stop`: keep #1936's `record_floor`/count-off handling and #1937's held-MIDI clears; order does not matter.
- `capture_midi`: #1936's `counting` pass flag and #1937's `holding`/`waited` are independent (Count Off and Wait for Note never run together); keep both.
- UI: `start_recording` (`note_start` → no pre-roll; #1936's count-off length) and `arm_recorder(lead_later)` vs #1936's arm with skip: pass both, one of them zero.
- Tests: every `Shared { .. }` literal needs `event_start` (#1937) and #1936's `countoff_left`.
- Re-run both PRs' playback tests (`wait`, `countoff`) and the held/live ordering test after folding.
