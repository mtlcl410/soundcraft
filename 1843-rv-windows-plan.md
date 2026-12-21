# #1843 / #1846 review round (2026-12-21): Windows runs (MIDI output to external gear, MIDI Thru)

**Queue position: last.** Run after everything already in the queue.

The PRs are NOT changed. The review fixes sit on fork test branches and wait for these runs and the user's OK.

| Role | Branch (fork) | Head |
|---|---|---|
| #1843 (WASAPI and ASIO) | `wintest/1843-rv` | **2c278858c** |
| #1846 (WASAPI) | `wintest/1846-rv` | **ab4ab0a80** |
| old #1843 head, for comparison only (D) | PR head `617351d0d` (`git fetch origin pull/1843/head`) | 617351d0d |

`git fetch fork wintest/1843-rv wintest/1846-rv` and check each head with `git log -1 --format=%H`.

What changed since `617351d0` (s0lidr0ck and MintTee reviews):
- merge of `main` `53350787` (13 conflicts; `callback.rs` and `lib.rs` on the audio path). The zh-Hans/pt-BR catalogs are now `main`'s.
- the chase leaves out CC 120-127; at one position only bank select goes before Program Change; tracks sharing a
  port and channel get every bank/program before any other controller.
- ports are opened on a short-lived thread of their own, not on the MIDI output worker, and a port that is not
  listed is not opened at all (no MIDI client per retry; on macOS a client per retry delayed another port's
  notes by up to 3 ms).
- the UI lists MIDI output ports only while a track is routed or a MIDI output menu is open, with one kept client.

Rules: fresh `SOUNDCRAFT_CONFIG_DIR` per run, `--control 0`, no system setting changed, private target dir per head,
deleted afterwards. **JOBS: `CARGO_BUILD_JOBS=4` for builds, 2 test threads (`--test-threads=2`), never two builds at once.**
Audio: TASCAM Model 12 at 48 kHz, buffer 256. MIDI: virtual ports (loopMIDI or the rig's), the Model 12's USB MIDI out.

## A. Build and tests (each head)
```
git checkout --detach <head>
set CARGO_TARGET_DIR=E:\sc-1843rv-target   (E:\sc-1846rv-target for #1846)   &  set CARGO_BUILD_JOBS=4
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p soundcraft-playback --all-targets --features asio -- -D warnings      (#1843 only)
cargo test -p soundcraft-playback -p soundcraft-mix -p soundcraft-engine -p soundcraft-ui-egui --no-fail-fast -- --test-threads=2
cargo build --release -p soundcraft                      (#1843: also --features asio for C)
```
New tests that must pass (#1843): `the_chase_leaves_out_channel_mode_messages_so_they_cannot_wipe_the_chased_controllers` (mix),
`at_one_position_the_program_goes_before_the_other_controllers`, `a_start_chases_every_program_on_a_shared_channel_before_the_controllers`,
`a_port_that_is_slow_to_open_does_not_hold_up_the_open_ones` (playback), `the_midi_output_ports_are_listed_only_while_a_track_or_a_menu_needs_them` (ui-egui).
Mac known failures, also on `main` `53350787` there: clippy `cognitive_complexity` in `edit_window/drag.rs` (rustc 1.100);
`toolbar_keyboard_activation…`, `toolbar_fit…1470…` (macOS-only test), `plugin_drag::an_instrument_dropped…`.
Report any other failure and whether it also fails on `main` `53350787`.

## B. #1843 on WASAPI (release build of 2c278858c)
1. Notes on the chosen channel at clip timing to a virtual port; Stop sends Note-Off, CC64 0, CC123; Mute on a MIDI track releases the sounding note.
2. MIDI against audio, compensation on and off, with the same method as at `617351d0` (12-10: about -1 ms with compensation; median about -17 ms, worst -34 ms without). Report median/worst for both.
3. Locate while stopped then Play: bank/program, controllers, then the note (4/4). Locate while playing a held note: old Note-Off and pedal up, then the chase, then the new note (4/4).
4. Chase order (new): a clip with CC121, CC7=90, CC0=1, Program 9 at one tick, and at a later tick CC7=50 and Program 3 at the same tick; a second track on the same port and channel with CC7=100. Locate past the first group and play: every B0 00 / Cx before any other B0; no B0 78-7F in the chase; at the later tick Cx 03 before B0 07 32 before the note.
5. Unplug (reviewer's case): track A to a virtual port playing 8ths (log arrival times), track B to the Model 12 USB MIDI out. Unplug the Model 12's USB for 10 s, plug back. Pass: A's intervals show no hitch at the once-a-second retries (compare max deviation before / during / after), B reads "unavailable" in the status line, reopens on replug with CC64 0 and CC123 first, no stuck note.
6. Port list: nothing routed, open the Mix window's MIDI output menu: the ports show (the first frame may be empty). Routed to the Model 12, unplug: the selector reads "(unavailable)" without opening the menu; replug: it clears.

## C. #1843 on ASIO4ALL (release build with `--features asio`, same head)
ASIO4ALL host profile per exe path; run check 25 first (PASS needed to claim Model 12). Playback only, so no #1737 base needed.
Repeat B.1, B.2 (alignment on and off) and B.3. Restore p5 and run c25 after.

## D. Optional comparison
B.5 on `617351d0d` (opening on the worker), to see whether the old head shows the hitch on Windows.

## E. #1846 on WASAPI (release build of ab4ab0a80)
The MIDI Thru smoke between two virtual ports as in `1846-windows-plan.md` sections B/C (unarmed silent; armed note, CC1 and
Note-Off re-channelled 1 -> 3; held note across Play/Stop gets one Note-Off; locate while holding leaves nothing hanging;
input-monitored thrus; clip + thru on one track each go out once), plus thru latency p50/max from `ui.inspect`.

Mac results at 2c278858c (UFX, Core Audio): MIDI against audio through a virtual port, compensation on: median
+0.02 ms (256) / +0.01 ms (64); off: -6.69 ms (256) / -2.67 ms (64), the reported lead; same as 617351d0. Unplug of a
virtual port while another plays to IAC: the other port's intervals stay within 0.27 ms (3 runs).

Report per head: SHA, PASS/FAIL table per step, numbers for B.2/B.5/C, and any warnings.
