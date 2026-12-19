# g12pub: Windows runs before publishing (2026-12-19)

Five branches were refreshed onto current `main` 04403a0d0 as new branches `g12pub/<name>` on the fork
(mtlcl410/soundcraft). The old `wintest/g12-<name>` heads were never run on Windows, so every Windows item below is
new. Heads: see the table (full SHAs in `pub-logs/<name>.summary`). These are the final heads to publish; nothing is
published yet.

**ASIO4ALL runs use the TEST-ONLY heads** `wintest/g12pub-<name>-with-1737` (table below): each is the plain head
merged with `30e367ace`, which is main 04403a0d0 merged with #1737 as `wintest/1737-stale-stamp` c7b408905 (#1737's
head 4667e8920 plus the stale-stamp fix). Without #1737 nothing records on ASIO4ALL. WASAPI runs use the plain heads.
None of the combine-time fixes (#2456 window 1d89fafa3, punch stamp 75e3a9f7e, count-off e6d3553ea) applies: #2456,
#1936 and the QuickPunch/TrackPunch chain are not in main 04403a0d0 nor in these branches.

Rules as before: fresh `SOUNDCRAFT_CONFIG_DIR` per run, control port only (`--control 0`), no system setting
changed, private target dir per branch, delete it afterwards. Shared material, hosts, baseline and logging are
`HANDSON-PLAN.md` section 0 (Model 12 at 48 kHz on WASAPI; ASIO4ALL through the per-exe host profile, Model 12 only;
`SYN` virtual MIDI port). Results go to `issues/<name>/pr-final.md` (`<WIN>` placeholders).

| Branch (fork) | Head | Scope | Build + tests | WASAPI hands-on | ASIO4ALL hands-on |
|---|---|---|---|---|---|
| g12pub/retrospective-record | ab7b46e32 | audio path (callback MIDI capture) | yes: playback, engine, ui-egui | RR1–RR5 | RR1–RR5 at the ASIO head |
| g12pub/track-output-to-track | 4fc1109b4 | audio path (user's matrix) | yes: engine, ui-egui | TO1–TO3 | TO1–TO3 at the ASIO head (TO2 records) |
| g12pub/src-quality | 5b1e865d3 | audio path (user's matrix) | yes: dsp, engine, ui-egui | SQ1–SQ3 | SQ1–SQ3 at the ASIO head |
| g12pub/global-midi-offset | e40ec15a3 | not audio path | yes: mix, engine, ui-egui | GM1 (smoke) | — |
| g12pub/system-usage | 5ae0563ef | not audio path | yes: ui-egui (the `tasklist` path compiles only on Windows) | SU1–SU3 | — |

| ASIO head (fork, TEST ONLY) | Head | Mac checks at this head |
|---|---|---|
| wintest/g12pub-retrospective-record-with-1737 | 8ca4891ad | fmt, clippy -D warnings, playback/engine/ui-egui tests (ui-egui `it`: toolbar + AU plug-in flakes only) |
| wintest/g12pub-track-output-to-track-with-1737 | 28cff3ec8 | as above |
| wintest/g12pub-src-quality-with-1737 | 74b705460 | as above, plus dsp |

The base merge 30e367ace also threads the engine's plug-in state generations into `Player::with_input` (main's
`with_generations` behaviour) and moves two blocks into helpers for the complexity lint; the retrospective-record merge
settles a punch tail before the retro buffer starts a new playback. ASIO build: `cargo build --release -p soundcraft
--features asio` at the ASIO head, its own target dir.

## 1. Build and tests (each branch)

```
git fetch fork g12pub/<name>; git checkout --detach <head>
set CARGO_TARGET_DIR=E:\sc-g12pub-target-<name>  &  set CARGO_BUILD_JOBS=6
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-<crate> ... --no-fail-fast      (crates from the table)
cargo build --release -p soundcraft                       (for the hands-on)
```
Known failures that are not ours: `toolbar_keyboard_activation…` and `toolbar_fit…` (fail on `main`). Report any
other failure with its name. system-usage: `system_usage::tests::the_process_memory_is_read` must pass (it runs
`tasklist`), and clippy must be clean for the `#[cfg(windows)]` `CommandExt` code, which the Mac never compiles.

## 2. retrospective-record (HANDSON-PLAN.md section 15, unchanged)

Setup as in section 14: `keys` = instrument track (subtractive_synth) on `SYN`, output Main, armed; other MIDI inputs
disabled with `setup.midi_input_devices`. Script: port `handson-mac/retrospective-record/run.py` (same steps).
- RR1 play from 0, SYN notes at ~1.0 and ~2.0 s, stop at ~4 s, `event.retrospective_record {}`: one clip on `keys`
  from 0 to the stop with 2 notes at ~48000 / ~96000 (± one buffer + 10 ms), one undo step.
- RR2 retro again: nothing added (`recorded 0`).
- RR3 notes while stopped, then retro: nothing.
- RR4 play with notes, then a record pass, then retro: nothing to recover.
- RR5 play, note-on at ~1 s, stop at ~2 s, note-off ~0.5 s after the stop, retro: the note is 1 tick long at its
  start (the measured reference gives length 0); the clip ends at the stop.
- Log `audio.health` before/after each case (xruns, late_callbacks, worst_load). Mac reference: Core Audio
  2026-12-17 at the old head 58d617231, RR1–RR5 PASS (RR5 per the corrected plan).

## 3. track-output-to-track (new)

Setup: `src` audio track playing `tone.wav` from 0, output Main; `Verb` = Aux Input (stereo), input `none`, output
Main; `Hw` = Aux Input with input `In 3-4`.
- TO1 `track.route_to_track {track: src, destination: Verb}`: reply `{bus: "Verb", created: true}`; `Verb`'s input
  and `src`'s output are that bus; one undo step. `Hw` as a destination is refused and nothing changes.
- TO2 play 0–4 s: `src` is heard through `Verb` (meters: `Verb` > −40 dBFS while `src` plays). Mute `Verb`: silent.
  ASIO4ALL: loopback SUB OUT L → In 3 recorded on `cap` at `wintest/g12pub-track-output-to-track-with-1737` 28cff3ec8
  (say so in the result) — tone present, then absent after the mute. WASAPI: meters only.
- TO3 Send: `track.route_to_track {track: src, destination: Verb, slot: 0, level_db: -6}` on a fresh session: send A
  goes to the new bus at −6 dB; re-target keeps level/pan/mute.
- MANUAL (user, either host): Mix window, Output of `src` → Track ▸ lists `Verb` only; pick it; Send A → Track ▸ same.

## 4. src-quality (new)

Material: `tone44.wav` = 44.1 kHz mono, 19 kHz sine at −6 dBFS, 5 s, written by the harness.
- SQ1 `ui.src_quality {}` replies `better` on a fresh config; Preferences › Processing shows the choice enabled.
- SQ2 For each of `low`, `better`, `best`: `ui.src_quality {quality}`, import `tone44.wav` into a 48 kHz session,
  read the imported source back (`session.inspect` + the converted file): length = round(5 s × 48000) for all; the
  RMS error against an ideal 19 kHz tone falls from low → better → best (same order as the dsp unit test).
- SQ3 Play the `best` import 0–4 s: `audio.health` xruns 0, no new WARN/ERROR (conversion is offline; the play is
  a smoke check per the audio matrix). ASIO4ALL: same play, health only.

## 5. global-midi-offset (Windows build/tests + one smoke)

- GM1 WASAPI: `keys` with one MIDI clip (note at 1 s); `event.midi_track_offsets {global: 4800}` replies
  `global 4800`; `{global: 25000}` clamps to 10000; open Setup › Preferences › MIDI: the field shows 10000 and is
  enabled. Play once: health clean.

## 6. system-usage (HANDSON-PLAN.md section 19)

- SU1 `ui.system_usage`: `process_bytes` > 0 within 2 s; two reads 2 s apart differ by less than 50%.
- SU2 `pulses.wav` copied to 10 min, opened from a saved session so it plays from disk: `streamed_files` 1;
  play 5 s, `late_samples` and `failed_reads` stay 0.
- SU3 MANUAL (user): Window › System Usage open for 10 s: no console window flashes every 2 s.

## 7. Mac results (Core Audio, done 2026-12-19)

UFX 48 kHz / 256, loop In 6, plain heads, scripts and logs in `handson-mac/<name>/` (`pub1/`, `results.md`):
- retrospective-record ab7b46e32: RR1–RR5 PASS (notes 225 / 375 samples early, within tolerance; RR5 1 tick).
- track-output-to-track 4fc1109b4: TO1–TO3 PASS (tone −9.7 dB through the aux = direct; −155.6 dB muted). MANUAL menu
  item not run.
- src-quality 5b1e865d3: SQ1–SQ3 PASS (error low → best −28.9 / −52.5 / −90.2 / −99.7 / −119.0 dB; lengths 240000).
