# #1843 / #1846 review round 3 (2026-12-22): Windows runs. QUEUE POSITION: LAST

Run after everything already in the queue. The PRs are NOT changed; the fixes sit on fork test branches and wait for
these runs and the user's OK.

| Role | Branch (fork) | Head | Scope |
|---|---|---|---|
| #1843 | `wintest/1843-rv2` (fast-forward from `a321eb567`) | **27326dd31** | build/tests + WASAPI + ASIO4ALL playback |
| #1846 | `wintest/1846-rv2` (fast-forward from `8974d5d3f`) | **031575951** | build/tests + WASAPI (MIDI Thru) |

`git fetch fork wintest/1843-rv2 wintest/1846-rv2`; check each head with `git log -1 --format=%H`.

What changed since the last Windows run (a321eb567 / 8974d5d3f, all passed):
- #1843 `ab9262942`: tracks sharing a port and channel are chased by time: each controller/program/bend/pressure takes
  the latest event of any of them (was: the last track in order won). An arriving track (unmuted, routed here) is chased
  with the tracks already on its channel. Worker-side only.
- #1843 `27326dd31`: merge of `main` `1965d66d4` (no conflicts; 111 files from main, incl. the audio path), so the
  `drag.rs` clippy lint is gone: **workspace clippy must now be clean**.
- #1846 `b4474ca81`: merge of the above (main's `MidiRecordInput` filter kept with this PR's output field).
- #1846 `5b3e9f0a5`: a track's own echo is left out of its take before the punch-in too (was: echoed Note-On in the
  pre-roll + echoed Note-Off in the range = note stuck from the punch-in to the end).
- #1846 `031575951`: `MidiOutput::of`/`all` no longer allocate on a malformed `midi.out` flag (audio callback path).

Rules: fresh `SOUNDCRAFT_CONFIG_DIR` per run, `--control 0`, no system setting changed, private target dir per head,
deleted afterwards. **JOBS: `CARGO_BUILD_JOBS=4`, `--test-threads=2`, never two builds at once.**
Audio: TASCAM Model 12 at 48 kHz, buffer 256. MIDI: teVirtualMIDI ports (KB, SYN) created BEFORE SoundCraft starts.

## A. Build and tests (each head)
```
git checkout --detach <head>
set CARGO_TARGET_DIR=E:\sc-1843rv3-target   (E:\sc-1846rv3-target for #1846)   &  set CARGO_BUILD_JOBS=4
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p soundcraft-playback --all-targets --features asio -- -D warnings      (#1843 only)
cargo test -p soundcraft-playback -p soundcraft-mix -p soundcraft-engine -p soundcraft-ui-egui --no-fail-fast -- --test-threads=2
cargo test -p soundcraft-model --no-fail-fast                                         (#1846)
cargo build --release -p soundcraft            (#1843: also a second build with --features asio for C)
```
New tests that must pass: #1843 (playback) `a_start_on_a_shared_channel_chases_each_value_from_the_latest_event_of_any_track`,
`a_track_arriving_on_a_shared_channel_keeps_the_later_value_of_the_track_already_there`,
`a_program_from_an_arriving_track_is_followed_by_the_channels_other_values`, plus round 2's six reap tests.
#1846 additionally (engine) `an_echo_that_starts_before_the_punch_in_leaves_no_held_note_in_the_take`,
(model) `reading_a_malformed_output_flag_borrows_its_error_and_the_lookup_skips_it`.
Mac at these heads: fmt and workspace clippy clean; only failures the two ui-egui toolbar tests
(`toolbar_keyboard_activation…`, `toolbar_fit…1470…`, macOS-only/known). Report any other failure.
Then, #1843 head only, the real-port reap test 3x on SYN (as in round 2):
`set SC_REAP_PORT=SYN` & `cargo test -p soundcraft-playback --lib -- --ignored hardware_a_real_port --nocapture --test-threads=1`

## B. #1843 on WASAPI (release build of 27326dd31)
As `1843-rv-windows-plan.md` B.1-B.4 (notes at clip timing on the chosen channel; Stop: Note-Off, CC64 0, CC123; Mute
releases; MIDI against audio median/worst with compensation on and off; locate while stopped then Play, and while
playing, 4/4 each; chase byte order), plus the NEW case:
5. Shared channel by time: two MIDI tracks to SYN on channel 1. "Late": CC7=100, Program 3, pitch bend +4000, channel
   pressure 90 at 1.0 s. "Early": CC7=20, Program 7, bend -4000, pressure 10, CC10=40 at 0.5 s. Play from 0 to 1.6 s,
   stop, note the device state from SYN's log (last value per controller/program/bend/pressure). Then Play from 2.0 s:
   the chase must give the SAME state (CC7 100, program 3, bend +4000, pressure 90, CC10 40), program before CC7, one
   CC7 only. Repeat with the track order swapped (create "Early" first). The Mac script is
   `~/sc-results4/reviews/1843-rv3/hwscripts/chase_time_iac.py` (replace the IAC port with SYN).
6. Arrival: "Late" muted while playing from 0; at 2.0 s unmute "Late" while playing: SYN gets Program 3, then CC7 100 etc.;
   swap roles (mute "Early", unmute at 2.0 s): SYN gets CC10 40 and nothing that sets CC7 back to 20.
Report the SYN byte logs.

## C. #1843 on ASIO4ALL (release build with `--features asio`, same head)
ASIO4ALL host profile per exe path; run check 25 first (PASS needed to claim Model 12). Playback only.
Repeat B.1, B.2 (compensation on and off; capture the ASIO4ALL output if the rig allows, else say "not measured"),
B.3 and the new B.5. Restore p5 and run c25 after.

## D. #1846 on WASAPI (release build of 031575951)
1. The MIDI Thru smoke as in `1846-windows-plan.md` B.1-B.8 (8 steps, KB -> SYN ch 3), thru latency p50/p95/max.
2. NEW, echo before the punch-in (B1): SYN set to ECHO what it receives back on its input. Track "Keys": MIDI, input
   `MIDI:*:*`, output `MIDI:3:SYN`, record-enabled, a clip note (pitch 64) from 1.5 s to 3.0 s. Pre/Post-Roll on,
   pre-roll 1 s, selection 2.0-4.0 s on Keys. Record; at about 2.6 s play note 60 on KB (0.2 s). Stop at about 5 s.
   Pass: the new clip at 2.0 s holds note 60 and NO note 64 (the old head 8974d5d3f should show a 64 held from 0 to the
   end: run it there too for comparison if time allows). Mac script: `~/sc-results4/reviews/1843-rv3/hwscripts/echo_punch_iac.py`.
3. NEW, malformed flag (B2): save a session with a MIDI track routed to SYN and armed; quit; edit the `.scraft` so its
   `midi.out.<id>` flag reads `17:SYN`; reopen, arm, play KB through thru for 10 s: no crash, the track shows no output,
   no WARN/ERROR beyond startup lines.

## Details for B.5, B.6, D.2, D.3 (control port; same commands the Mac scripts use)
Common: `session.new {"name":"rv3","sample_rate":48000}`; `ui.audio_device {"system":"WASAPI" (or "ASIO"), "output":<Model 12>, ...,"buffer_size":256}`.
A clip with controllers: write a .mid (960 PPQ, 120 bpm, one track, channel 1), `file.import_midi {"path":..., "at":0}`
(makes an instrument track holding the clip), then `track.midi_output {"tracks":[<id>], "output":"MIDI:1:SYN"}`
(instrument tracks play to external outputs too; the Mac script copies the clip into a MIDI track, either works).
- B.5 files (mido): late.mid = at 1.0 s (tick 1920): CC7 100, program_change 3, pitchwheel +4000, aftertouch 90; a dummy
  note pitch 40 vel 1 at 5.0 s. early.mid = at 0.5 s (tick 960): CC7 20, program_change 7, pitchwheel -4000, aftertouch 10,
  CC10 40; dummy note 41 at 5.0 s. Import late then early (order 1), new session, early then late (order 2).
  `transport.play {"from":0}`, wait 1.6 s, `transport.stop`; device state = last value per CC/program/bend/pressure on
  SYN's log. Then clear the log, `transport.play {"from":96000}`, wait 0.6 s, stop. PASS: same state (CC7 100, program 3,
  bend E0 20 5F (+4000 = 12192 → lsb 0x20, msb 0x5F), pressure 90, CC10 40); C0 03 before B0 07 64; exactly one B0 07 xx in the chase.
  On the old head (a321eb567) the chase gave the second-imported track's values (order 1: CC7 20, program 7).
- B.6: order 1 session. `mix.mute {"tracks":[<late id>], "value":true}`, `transport.play {"from":0}`, at 2.0 s (while
  playing) `mix.mute {"tracks":[<late id>], "value":false}`, stop at 2.6 s. PASS: after the unmute SYN gets C0 03 then the
  channel's values (B0 07 64 …). Then the reverse: mute "early", unmute at 2.0 s. PASS: B0 0A 28 arrives and no B0 07 14.
- D.2 needs a TWO-WAY port: SYN must send back on its own INPUT side, byte for byte and at once, what SoundCraft sends to
  its output (the rig's SYN logger in echo mode, as used for the round-1 "bug A" loop test). The echo has to arrive on an
  input with the same name as the output port, or it is not treated as the track's echo. KB is a separate one-way input
  for the played note. Steps: make keys.mid with note 64 vel 90 from 1.5 s to 3.0 s (ticks 2880-5760); import it,
  `track.midi_output {"output":"MIDI:3:SYN"}`, `track.input {"input":"MIDI:*:*"}`, `mix.record_arm {"value":true}`,
  `options.pre_roll {"length":48000}`, `options.pre_post_roll {"value":true}`, `edit.select {"tracks":[<id>],
  "start":96000,"end":192000}`, `session.save_as`. `transport.record`; ~1.6 s later send note 60 on KB for 0.2 s; stop at
  ~5 s. `session.save` and read the .scraft: the track's new clip at start 96000. PASS: it holds pitch 60 and NO pitch
  64. SYN's log must show 92 40 5A in the pre-roll (else the setup didn't produce the echo case: report that).
- D.3: make a session with a MIDI track (input MIDI:*:KB, output MIDI:3:SYN), save, quit. In the .scraft the flag is a
  string in the edit flags list, e.g. `"midi.out.1=3:SYN"`: change it to `"midi.out.1=17:SYN"`. Reopen
  (`session.open {"path":...}`), arm the track, play KB notes for 10 s (thru), also `transport.play` for 5 s. PASS: no
  crash, nothing on SYN, no new WARN/ERROR in the log; `track.midi_output` on that track then accepts `MIDI:3:SYN` again.

Report per head: SHA, PASS/FAIL per step, B.2/C numbers, byte logs for B.5/B.6/D.2, test totals, warnings.
