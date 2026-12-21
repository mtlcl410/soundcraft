# Windows plan: device-family review round (#2025, #2112, #2113, #2115) + #1736 follow-up (2026-12-21)

Queue position: END of the Windows queue. TEST branches only (fork mtlcl410); nothing goes to a PR branch.
Private `CARGO_TARGET_DIR` per head, never shared. `CARGO_BUILD_JOBS=4` for builds, `RUST_TEST_THREADS=2` for tests.
Anything that needs a physical unplug or replug is **not run** in this round (mark it so in the report).

## Heads
| PR | Fork branch | Head | Contains |
|---|---|---|---|
| #2025 | `wintest/2025-rv` | `2247ab4a57cbf1eb9f487012c4ca969fa3996839` | review fixes (reopen cap counts a run of resets; shared-capture failure reopens input first) + merges of #1737 `c7b40890` and #1775 `29edc005` |
| #2112 | `wintest/2112-rv` | `6c624e790ce69f91708528abc3a53e4bdd78a866` | quick 200 ms look only while the input delivers + #2025 above |
| #2113 | `wintest/2113-rv` | `74a4483e92aa2059c609b725b994eaf151f8f007` | fallback keeps the saved rate (ui.json); stand-in open in the fallback test + #2112 above |
| #2115 | `wintest/2115-rv` | `b0127dc0d7bc4ccc8ff933b445dab9ad5ec11f6f` | arrival reopen with no output retried; only the input missing plays on; `audio.health.waiting_for`; two tests off real time + #2114 `821e0481` + #2113 above + one test logger for #1737's and #2114's log tests (`b0127dc0`, belongs in #2114's merge) |
| #1736 follow-up | `wintest/1736-followup` | `1a91f193cc764d636aa7fd04f27e3cc323bf27b5` | `wintest/1736-rv` `3f0f1da7` (record offset headless/command) + bounce/export settle a punch tail `eccc7bb6` |

All heads contain #1737, so ASIO4ALL runs on the plain heads (no -with-1737 branch needed).
Details of each change: `~/sc-results4/reviews/device-family-rv-plan.md` (Mac copy; summary below).

Mac results at these heads: device-family-rv-plan.md, "Round 2" (Core Audio launch/Apply, loop take 35/35 at -1 on
every head, input-only missing PASS on #2115; no rate changes, no unplug).

## A. Build + tests (each head)
```
git fetch fork wintest/2025-rv wintest/2112-rv wintest/2113-rv wintest/2115-rv wintest/1736-followup
git switch -C t<n> fork/<branch> ; git log -1 --format=%H      # must equal the head above
set CARGO_TARGET_DIR=<private dir for this head> & set CARGO_BUILD_JOBS=4 & set RUST_TEST_THREADS=2
cargo fmt --all --check
cargo build --release -p soundcraft --features asio
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p soundcraft-playback --features asio -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-ui-egui
cargo test -p soundcraft-playback --features asio
```
Targeted: `cargo test -p soundcraft-ui-egui --lib -- reset_tests signal_tests device_return_tests` (#2025..#2115);
`-- a_bounce_or_export_during a_save_during_a_punch` (#1736 follow-up).
Known failures/flaky: toolbar_keyboard_activation, toolbar_fit, plugin_drag instrument drop (fails on #1736's head too),
strip_silence, the mix stream racing test, plugin_manager.

## B. ASIO4ALL (Model 12 only, 48 kHz / 256, loop SUB OUT L -> In 3); restore p5 + level check first, c25 after
Run on `wintest/2115-rv` (whole stack); W1 and W2 also on `wintest/2025-rv` and `wintest/2113-rv`.
- W1 Launch x3, three same-setting Applies, buffers 64/256/1024: each ASIO4ALL reset after our open is reopened
  automatically (log "the driver answering that open"), never "left to the user"/"kept asking"; Record 12/12 on the
  first press; status empty ~5 s after the reopen notice. `audio.health` -> `waiting_for: null` (#2115 head).
- W2 Apply 44.1 kHz: #2112 silence notice, then #2113 goes back to 48 kHz with its note; quit; `ui.json` must
  still hold `"sample_rate": 44100`; relaunch -> same fallback and note; Apply 48 kHz -> `ui.json` 48000.
- W3 20 min monitoring with a take each minute: no automatic reopen beyond the ones right after opens.
- W4 If any run logs "the shared driver lost the output's buffers", the next line must be an input-first open and,
  on failure, a single "No audio input" (no repeat). Report whether it was hit (cannot be forced).
- W5 (#1736 follow-up head) record offset -96000 (`ui.set {"record_offset": -96000}`), play, punch in on the fly at
  2 s, Stop at 5 s, send `file.bounce_mix` at once over the control channel: the cap clip must already be in the
  session when the bounce returns (session.inspect), not ~2 s later. On the Mac the take was already placed when the
  Stop command returned, so this path may not show the race: report what the log shows and whether the tail was
  still pending when the bounce ran.
- NOT RUN (needs unplug): Model 12 unplugged while recording/stopped and replug; arrival reopen with no output;
  `waiting_for.interface_away`.

## C. WASAPI (Model 12 by name and default; Realtek built-in)
- W6 Monitor smoke, buffers 64/256 (`wintest/2115-rv`, `wintest/2025-rv`): no WARN beyond ring/trim/xrun.
- W7 Input-only missing, without unplugging: ui.json with output = Realtek speakers and input = a name that does
  not exist (e.g. "No Such Mic (test)"): launch -> output plays (transport position advances), status names the
  missing input, `audio.health.waiting_for` = `{side: "input"}`, log has no "opened in its place".
- W8 #1942 states S2/S3 (#2112 head): silent-take notice instead of a plain "Recorded".
- NOT RUN (needs unplug): output endpoint unplugged/replugged; the missing input coming back.

## D. Report
Per head: SHA, build/clippy/test counts (+ known failures), each W-case PASS/FAIL/NOT RUN with the log lines that
decide it. Clean the private targets afterwards.
