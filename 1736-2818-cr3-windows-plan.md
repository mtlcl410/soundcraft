# Windows plan: #1736 CodeRabbit round 3 (22ceffcb6), on #1736 and #2818 (2026-12-20)

## Branches (fork mtlcl410; the PR branches `work/g01-record-placement` and `g01/input-offsets` are NOT pushed)
- `wintest/1736-cr3` = `22ceffcb6`: the #1736 PR branch candidate, one commit on #1736's head `82be9b0c1`
  (the heard-position punch cut). Three CodeRabbit findings (#2818 threads 4992934134 / 4992934143 / 4992934147,
  all #1736 code):
  - **pass_ended**: a pass that plays to its end and stops by itself (the transport reaches the end of the
    selection / play range) no longer goes through the punch-out cut, which moved the punch end earlier by the
    output latency + the compensation. It keeps the selected punch range.
  - **pass_moved on restart**: Play Edit (`transport.play_selection`) and Half-Speed (`transport.half_speed`)
    while recording start the pass again from elsewhere; like a jump (PlayFrom / Locate) they now mark the pass
    moved, so a later punch-out keeps the punch range instead of cutting at the restart position.
  - **record offset at finish_recording**: a record offset changed on the Stop's frame (after the plan followed
    it) now reaches the take plan autosaved through the punch tail, so recovery places the take by the offset
    its finishing uses (the tail already had it).
  UI thread only; the playback callback is unchanged.
- `wintest/1736-cr3-with-1737` = `c6afec0c5`: TEST ONLY, never for merging. The #1736 ASIO test head `c8d418463`
  (#1736 `82be9b0c1` + #1737) + a merge of `22ceffcb6` (clean). ASIO4ALL recording needs #1737's input-first open.
  macOS: fmt check, workspace clippy -D warnings and the soundcraft-ui-egui lib tests pass.
- `wintest/2818-cr3` = `5174e0679`: #2818 head `3e262628e` + the same fix. TEST ONLY.
- `wintest/2818-cr3-with-1737` = `4b611608f`: that merged into the #1736 + #1737 test head. TEST ONLY.

## Test scope
Audio-path PR: WASAPI + ASIO4ALL at these heads (Core Audio on the Mac). Placement itself is unchanged from
`82be9b0c1`; only which punch range the take is cropped to changes. WASAPI on the plain heads, ASIO4ALL on the
-with-1737 heads. Use a private `CARGO_TARGET_DIR` per head, never shared; CARGO_BUILD_JOBS=6.

## A. Build + tests (each plain head: `wintest/1736-cr3`, then `wintest/2818-cr3`)
```
git fetch fork wintest/1736-cr3 wintest/1736-cr3-with-1737 wintest/2818-cr3 wintest/2818-cr3-with-1737
git switch -C t1736cr3 fork/wintest/1736-cr3       # 22ceffcb6
cargo fmt --all --check
cargo build --release -p soundcraft
cargo clippy --workspace --all-targets -- -D warnings
cargo test --no-fail-fast -p soundcraft-playback -p soundcraft-engine -p soundcraft-mix -p soundcraft-ui-egui
cargo test -p soundcraft-ui-egui --lib -- punch_out punch_range restart ends_by_itself record_offset punch_tail
```
The 3 new tests must pass: `a_pass_that_ends_by_itself_keeps_the_punch_range`,
`a_punch_out_after_a_restart_keeps_the_punch_range` (Play Edit and Half-Speed),
`the_take_plan_takes_the_record_offset_of_the_punch_out`. Repeat at `wintest/2818-cr3` (`5174e0679`), plus
`cargo test -p soundcraft-ui-egui --test it -- input_offsets`. Known failures elsewhere: `toolbar_keyboard_activation`,
`toolbar_fit`, `plugin_drag::an_instrument_dropped_on_an_instrument_slot_becomes_the_instrument` (fail without
the fix too); flaky under load: `agents::tests` token-file tests, `plugin_manager`, `strip_silence`. Note any other
failure and whether it passes alone. On the -with-1737 heads: release build +
`cargo test -p soundcraft-playback -- delay_compensation compensation_of_the_block input_latency`.

## Setup for B-D (both drivers)
No inserts unless stated, compensation on, pre-roll off (record_start = 48000), punch 1-2 s (48000-96000).
Existing material first: a plain ~4.3 s pass from 0 on `cap` at record offset 0 (clip start 0, length L0, source
offset O0). Read every clip on `cap` afterwards (start, length, source offset). Script base
`~/sc-results4/hw-loop/pdc-1736mm/run.py` (WASAPI: structural only, the input is silent; ASIO4ALL: `cap` on In 3,
check the returned level on In 3 first). x3 each, on WASAPI shared (Model 12, 48 kHz / 480) at `wintest/1736-cr3`
and `wintest/2818-cr3`, and ASIO4ALL (48 kHz / 256) at `wintest/1736-cr3-with-1737` and
`wintest/2818-cr3-with-1737`. Check 25 PASS (Model 12, the per-exe ASIO4ALL profile for this exe path) before
claiming the Model 12.

## B. A pass that ends by itself keeps the punch range (pass_ended)
Post-roll off, playback range = the selection, so the transport stops by itself at 96000. To make the old cut
visible on WASAPI (no output latency reported), put 2 Maximizers (142) on the playing source track so the
compensation is non-zero; on ASIO4ALL the output latency alone shows it. Start the pass, do not press Stop.

| # | setup | expected on `cap` |
|---|---|---|
| B1 | 2 Maximizers on src, post-roll off | the transport stops by itself; the punch clip ends exactly at 96000 (not 96000 - 142 on WASAPI, not 96000 - output latency - 142 on ASIO4ALL); the existing clip resumes at 96000 with source offset O0 + 96000 and ends at L0 |
| B2 | as B1, post-roll 10 ms (shorter than the round trip) | as B1: ends at 96000 |
| B3 (optional) | as B1, but the pass stops at the session end (src material and session ending at 2.000 s, playback past the selection) | as B1: ends at 96000 |

Optional failing-first: B1 once at `82be9b0c1` (WASAPI) / `c8d418463` (ASIO4ALL): the clip ends about 142 (WASAPI)
or output latency + 142 (ASIO4ALL) before 96000 and the existing clip resumes there.

## C. Play Edit / Half-Speed while recording does not cut the take at the restart point (pass_moved)
Punch 1-2 s as above, post-roll on, no inserts. Start the punch pass; at about 1.3 s set the selection to a point
inside the punch (e.g. 1.2 s) and send `transport.play_selection` (C1) or `transport.half_speed` (C2) while
recording; recording continues. Then punch out with `transport.record` at about 1.7 s (C1a/C2a) or Stop at about
1.7 s (C1b/C2b). Note R = the restart position and S = `transport.status` right after the punch-out/Stop.

| # | expected on `cap` |
|---|---|
| C1a/C2a | the restart marks the pass moved, so the punch-out keeps the punch range: the punch clip is the take trimmed to 48000-96000 (as after a jump), NOT cut at R or at the heard position of the punch-out; the existing clip outside the punch intact, resuming at 96000 |
| C1b/C2b | as C1a: the take is trimmed to the punch range only (a Stop after a restart behaves like a Stop after a jump) |

Report every clip, R and S. A punch clip ending near R, or near S minus the output latency, means the restart
was not marked. Optional failing-first: C1a once at `82be9b0c1` / `c8d418463`: the clip is cut at the heard
position of the punch-out (computed from the restarted pass). Note: the separate "a restart ends the pass" rule
(restart-ends-pass plan, stacked on #2454) is not in these heads; here the pass keeps recording through the restart.

## D. Record offset changed on the Stop's frame (finish_recording), only if scriptable
The control port runs every queued request in one frame (`control::drain`, up to 64). Send `ui.set
{"record_offset": -48000}` and `transport.stop` pipelined in one socket write (no wait for the first reply), during
a punch pass started at record offset 0, no inserts, post-roll on. The tail then lasts about 1 s (|R| + round
trip): kill the process (taskkill /F, not Quit) about 0.3 s after the Stop, inside the tail. Relaunch and recover.

| # | expected |
|---|---|
| D1 | the recovered take is placed by the new offset (48000 earlier than at offset 0: the punch clip's source offset 48000 more than an offset-0 pass); the same clips as the same pass finishing normally (no kill), x3 |

If the client cannot pipeline the two requests (the second lands on a later frame, seen as the plan already
having -48000 before the Stop), skip D and say so: the unit test covers it. Optional failing-first at
`82be9b0c1`: the recovered take sits at the old offset (48000 later than the finished one).

## E. Regressions (rerun as before)
- B6a / B6b from `1736-cr2-windows-plan.md` on `wintest/1736-cr3` (WASAPI) and C5 on `-with-1737` (ASIO4ALL):
  B6a (Stop about 10 ms after the punch-out, the punch runs to its end) ends exactly at 96000; B6b (Stop at about
  1.5 s, inside the punch) ends at the heard position of the Stop (`82be9b0c1`): on WASAPI without inserts the
  rendered position at Stop (S + about one frame, see `1736-cr2-b6b-analysis.md`), on ASIO4ALL that minus the
  output latency; the existing clip resumes there. Must match the `82be9b0c1` results.
- E1-E3 from `2818-merge-windows-plan.md` on `wintest/2818-cr3` (WASAPI) and `wintest/2818-cr3-with-1737`
  (ASIO4ALL): E1 ends exactly at 96000; E2 and E3b end at the heard position of the Stop (as B6b), `cap2` not
  later than `cap`; E3a both punch clips end exactly at 96000. Must match the earlier results at these cases.

## F. Report
Per head: SHA, driver, buffer, build/clippy/test results (counts and failures), the tables filled in (every clip on
`cap`, S, R), the WASAPI fallback log line, WARN/ERROR lines in app.log, and anything that differs from the
expectations. Restore the p5 profile and run c25 after ASIO.
