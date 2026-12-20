# #2830 CodeRabbit round (2026-12-20 b): Windows runs for the Click track delay-line fix

PR #2830 (Click track strip) stays at `fix/2828-click-track-strip` **3647f62d7**. Two of its own threads
(4990554361 lib.rs:542, 4990554364 strip.rs:651) are fixed in real-time mix code and are **NOT pushed** to the PR
branch. No reply has been posted on them yet.

| Branch (fork mtlcl410, TEST ONLY, pushed 2026-12-20 without force) | Head | What it is |
|---|---|---|
| wintest/2830-cr | 2ecb5e1c4 | 3647f62d7 + fix: the Click track's click is generated where the transport (or count-off) is and held back through a delay line; its sends' automation clock counts that delay |
| wintest/2830-cr-with-1737 | e349048b2 | TEST ONLY: `wintest/1936-merged-main-with-1737` (e6d3553ea: #1936 + main + #1737) merged with wintest/2830-cr. Clean merge |

Both branches are on the fork: `git fetch fork wintest/2830-cr wintest/2830-cr-with-1737`, then check the heads with
`git log -1 --format=%H` (2ecb5e1c4…, e349048b2…). The PR branch is still not pushed.

Mac checks at 2ecb5e1c4: fmt, `clippy --workspace --all-targets -D warnings` clean; `soundcraft-mix` all pass (161 lib).
Failing first at 3647f62d7: `a_click_held_back_past_the_count_off_keeps_every_beat_once` (from between two beats: the
count-off's last beat missing at 102001, a timeline beat at 114001 instead) and
`a_click_tracks_send_age_counts_the_clicks_delay` (`Known(0)` instead of `Known(300)`).

Rules as in `pub-windows-plan.md`: fresh `SOUNDCRAFT_CONFIG_DIR`, `--control 0`, no system setting changed, private
target dir (delete it afterwards). Model 12 at 48 kHz, capture of the main output as in the earlier #2830 runs
(H0-H4).

**WASAPI** uses `wintest/2830-cr`. **ASIO4ALL** uses `wintest/2830-cr-with-1737` (per-exe host profile, Model 12; check
25 PASS first).

1. Build and test: `cargo test -p soundcraft-mix -p soundcraft-playback -p soundcraft-engine`.
2. Regression: H0-H4 and the 2-bar count-off case exactly as in the earlier #2830 runs; same expected results.
3. CL1 (the fixed case). The fix only shows when the delay compensation is longer than a beat less the 30 ms blip,
   so: tempo 300 BPM (beat 200 ms), Options › Click and Count Off (1 bar) on, Delay Compensation on. Create Click
   Track. Add an audio track with the built-in pitch shifter (0 semitones) in every insert slot, so the track delay
   compensation is at least 200 ms (log the value the engine reports). Put the insertion point 100 ms after a beat
   (between two beats) and press Play. Capture 3 s of the main output.
   Expect: clicks every 200 ms (±1 buffer) from the first count-off click on, the 4 count-off clicks (first one
   accented) and then the timeline's beats, with no missing and no extra click around where the transport starts.
   Before the fix the count-off's last click was missing and a click 100 ms off the grid came in its place.
4. CL2: the same setup, loop playback on a selection 1.5 beats long (300 ms) starting on a beat, no count-off. Expect
   the clicks of each round in place (200 ms then 100 ms apart, alternating) and none from before the loop start.
5. CL3 (regression, short delay): remove all but one pitch shifter; H1 (Click track at 0 dB) as before, and the click
   still on the beat of a track's audio (the pulse check of the earlier runs, if it was run).
6. Record xruns for every run.

Results go to `pt-compare/issues/click-track-fader-mute/2830-cr-results.md`. After both hosts pass, and with the
user's OK, 2ecb5e1c4 is fast-forwarded onto `fix/2828-click-track-strip`, 4990554361 and 4990554364 get their replies,
and the PR body takes the change.
