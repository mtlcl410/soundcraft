# #2830 batch-11 alignment (2026-12-21 e): Click track solo-immune and printed in bounces, Windows runs

PR #2830 (Click track strip), PR branch `fix/2828-click-track-strip` stays at **f93d2a6c0** (not pushed).
This round builds on `3ccc05c68` (the CodeRabbit 4997469077 fix, queued earlier as round 1221d): if 1221d has
not run yet, these heads cover it (they contain 3ccc05c68), so run this plan instead of the 1221d one.

| Branch (fork mtlcl410, TEST ONLY, fast-forward pushed 2026-12-21) | Head | Host |
|---|---|---|
| wintest/2830-cr | f71a92bfa (3ccc05c68 + 13e80f33c solo + f71a92bfa bounce) | WASAPI |
| wintest/2830-cr-with-1737 | d60f12a62 (84f7060d8 + f71a92bfa, clean merge) | ASIO4ALL (per-exe host profile, Model 12, check 25 PASS first) |

`git fetch fork wintest/2830-cr wintest/2830-cr-with-1737`; check both heads with `git log -1 --format=%H`.

What changed (measured in an established DAW, batch 11 case 11-5):
- 13e80f33c: another track's solo no longer mutes the Click track (it is not implicit-muted); its own mute still
  silences it; soloing the Click track itself mutes the others.
- f71a92bfa: an offline Bounce Mix / stems / export prints the Click track's click (as playback hears it, accented
  on bars). With no Click track the click still goes to the main output in playback only (kept on purpose) and stays
  out of bounces.

Rules as in pub-windows-plan.md: fresh SOUNDCRAFT_CONFIG_DIR, `--control 0`, no system setting changed, private
target dir (delete it afterwards). JOBS: CARGO_BUILD_JOBS=4 for the build, 2 for tests; never two builds at once.

1. `cargo build --release -p soundcraft`; `cargo test -p soundcraft-mix -p soundcraft-playback`. New / changed
   tests: `a_click_track_is_not_muted_by_another_tracks_solo`, `a_bounce_with_a_click_track_prints_the_click_as_playback_hears_it`
   (replaces `a_bounce_with_a_click_track_matches_playback_without_the_click`), the solo part of
   `click_track_fader_mute_inserts_and_solo_govern_the_click`; plus 1221d's
   `send_age_tests::a_click_tracks_send_age_follows_the_held_click_when_the_alignment_changes`.
2. Regression on each host: H0-H4 and BRK (a/b/c, two reps each) as in the 1221a/b runs. Expect the same results.
3. SOLO (new), on each host, 120 BPM, Options > Click on, Create Click Track, capture the main output as in H1:
   S0 nothing soloed; S1 another (muted) track soloed; S2 the Click track soloed; S3 another track soloed and the
   Click track muted; S4 the same, unmuted. Expect S1 = S2 = S4 = S0 (+-1 dB), S3 silent (loopback floor).
   Mac Core Audio at f71a92bfa: S0/S1/S2/S4 -12.7 dBFS, S3 -98.8 dBFS.
4. BOUNCE (new, offline; once per host build is enough): 120 BPM 4/4, Options > Click on, one empty audio track
   "other". `file.bounce_mix` 0..192000 to 32f WAV: B0 no Click track (expect silence); B1 after Create Click
   Track (expect 8 clicks at 0, 24000, ... 168000 +-2, beats 1 and 5 louder: Mac -9.42 vs -11.89 dBFS);
   B2 "other" soloed (expect = B1); B3 Click track muted (silence); B4 Options > Click off (silence).
5. Record xruns and late callbacks for every live run. Results to
   `pt-compare/issues/click-track-fader-mute/2830-b11-results.md`.
Mac reference script: `~/sc-results4/pt-compare/issues/click-track-fader-mute/ca-b6f6/run.py` parts `solo` and
`bounce` (added 2026-12-21).
