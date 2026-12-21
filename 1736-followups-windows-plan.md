# Windows plan: #1736 follow-up branch (0113a1c9c), WASAPI + ASIO4ALL (2026-12-21)

Queue position: END of the Windows queue. This item REPLACES the `wintest/1736-followup` (`1a91f193`) part of
`device-family-rv-windows-plan.md` (skip W5 and the #1736 follow-up head there; the other heads stay).
TEST branches only (fork mtlcl410); nothing goes to a PR branch. Private `CARGO_TARGET_DIR` per head, never
shared; `CARGO_BUILD_JOBS=4`, `RUST_TEST_THREADS=2`. Clean the private targets afterwards.

## Heads
| head | fork branch | SHA | driver |
|---|---|---|---|
| plain | `fix/1736-followups` | `0113a1c9c` | WASAPI (structural; the WASAPI input is silent) |
| test only | `wintest/1736-followups-with-1737` | `b0c86a650` = `10670d122` (#1736 ASIO test head `wintest/1736-cr-1221b3-with-1737`: 4b1409c7b + 4e6ae8385 + 928df2ed6 + #1737) + merge of `0113a1c9c` (clean) | ASIO4ALL (Model 12, 48 kHz / 256, loop on `In 3`) |

`0113a1c9c` = #1736 `22ceffcb6` + `4b1409c7b` (Half-Speed settles the tail) + `4e6ae8385` (pass-end race) +
`928df2ed6` (the punch tail waits for the input frames covering the punch end) + `1a91f193c`:
`e7b92c844` (headless `record_offset` check), `3f0f1da74` (Playback Engine's Record offset field runs
`ui.audio_device`), `eccc7bb64` (`file.bounce*` / `file.export*` settle a pending punch tail first, now through the
frame-covering wait of `928df2ed6`). New on hardware: the last three and their combination.

## A. Build + tests (each head)
```
git fetch fork fix/1736-followups wintest/1736-followups-with-1737
git switch -C tfu fork/fix/1736-followups ; git log -1 --format=%H     # 0113a1c9c...
set CARGO_TARGET_DIR=<private> & set CARGO_BUILD_JOBS=4 & set RUST_TEST_THREADS=2
cargo fmt --all --check
cargo build --release -p soundcraft            (-with-1737 head: add --features asio)
cargo build --release -p soundcraft-cli
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-ui-egui
cargo test -p soundcraft-ui-egui --lib -- punch_tail half_speed ends_by_itself a_bounce_or_export a_save_during
cargo test -p soundcraft-engine --lib -- headless_checks_the_record_offset
```
Known failures: `toolbar_keyboard_activation`, `toolbar_fit`, `plugin_drag` instrument drop (fail on #1736's head
too); flaky under load: `strip_silence`, `plugin_manager`, `agents::tests` token-file tests.

## Setup for B-E (both drivers)
As in `1736-2818-cr3-windows-plan.md`: no inserts unless stated, compensation on, pre-roll off, punch 1-2 s
(48000-96000) over an existing plain ~4.3 s pass from 0 at record offset 0 on a fresh `cap` track. Mac script for
reference: `~/sc-results4/reviews/cr3-mac/run_fu.py` (+ `fu_extra.py`). WASAPI shared (Model 12, 48 kHz / 480) on
the plain head; ASIO4ALL at 256 on the -with-1737 head (restore p5, level check on In 3 first, c25 after).
Read `audio.health` (xruns, late callbacks) after each block and report it.

## B. Pass that ends by itself, x10 each (B1, B2)
2 Maximizers on src. B1 post-roll off; B2 post-roll 10 ms. The transport stops by itself; the punch clip ends
exactly at 96000, the old clip resumes at 96000 with offset O0 + 96000. Report the punch take's frame count and
any `punch take placed short` line (expect none).

## C. Play Edit / Half-Speed restart during the punch (Cpa, Cpb, Cha, Chb), x1 each
As `1736-2818-cr3-windows-plan.md` C: no cut at the restart point R or at S; the punch clip ends at the take's own
end (<= 96000), the old clip resumes there.

## B6. Record offset +480, x3 each
B6a: Stop ~10 ms after the punch-out, ends exactly at 96000. B6b: Stop at ~1.5 s, ends at E of `punch range ended
at E: rendered to R, heard B behind` (E = R - B), old clip resumes at E.

## BT. Bounce / export while the punch tail is pending (NEW)
The control port runs every queued request in one frame (`control::drain`), so send `transport.stop` and the
bounce in ONE socket write (no wait for the first reply); the bounce then runs while the tail is pending.
- Bus `capbus` (`mix.new_bus {"name":"capbus"}`); each fresh `cap` track goes to it (`track.output
  {"output":"capbus"}`, no live feedback: nothing reads the bus). The base pass is recorded with src muted (silent),
  then src unmuted, post-roll 1 s, punch 48000-96000.
- BTa: Stop just past the punch end (position >= 96480); BTb: Stop at ~1.5 s (mid-punch, cut at the heard
  position). In the same write as the Stop: `file.bounce_mix {"path": now.wav, "source": "capbus", "start": 0,
  "end": 206400, "bit_depth": "32f", "dither": false}`. After the transport stops, wait 2 s and bounce again to
  2s.wav. x3 each.
- Expect: both bounces succeed, are sample-identical (max |diff| = 0) and hold the 0.5 pulse at ~48000 (the punch;
  the base is silent, so a bounce without the punch has no pulse there). On WASAPI the input is silent: compare
  the two bounces and check the punch clip is in the session (a single punch clip from 48000) instead of the pulse.
- Probe once each (a/b): `transport.stop`, `session.inspect {"detail":"full"}`, bounce in one write: report the
  cap track's clips in the inspect reply (shows whether the tail was still pending in that frame).
- Export once each (a/b): the same with `file.export_session_text {"path": now.txt, "replace": true}`; the text
  must equal the export made 2 s later.
- Optional: ASIO4ALL record offset -96000 (`ui.audio_device {"record_offset": -96000}`), punch in on the fly at 2 s,
  Stop at 5 s, bounce in the same write; the bounce must hold the punch (the tail is ~2 s here).

## RO. record_offset refused
- Control port (the app): `ui.audio_device` with 96001, -96001, 1.5; `setup.playback_engine` 96001 and 1.5;
  `setup.hardware` -96001; `ui.set {"record_offset": 200000}`: each refused with an error naming
  `record_offset`; `ui.audio_device {}` still reports 0 afterwards. `setup.playback_engine {"record_offset": -96000}`
  is taken (reports -96000). Reset to 0.
- Headless: `soundcraft-cli run --cmd "setup.playback_engine={\"record_offset\":96001}"` (and `setup.hardware`,
  -96001, 1.5): refused with an error naming `record_offset`; `--cmd "setup.playback_engine={\"record_offset\":-96000}"`:
  reply has `"applied": false` and `"record_offset": null`.
- Panel (`3f0f1da74`), only if scriptable: Setup > Playback Engine, set the Record offset field to 480 (click the
  field, type, Enter); `ui.audio_device {}` then reports 480 and a B6-style punch is placed 480 later. There is no
  readable journal of UI commands, so report only that the value took effect.

## Report
Per head: SHA, driver, buffer, build/clippy/test counts (+ known failures), each case PASS/FAIL with clips, frame
counts, bounce diffs, reply times, WARN/ERROR lines from app.log and `audio.health` per block.
