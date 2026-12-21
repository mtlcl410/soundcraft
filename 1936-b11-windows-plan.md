# #1936 batch-11 alignment (2026-12-21 e): new sessions count off only for record passes, Windows runs

PR #1936 (Count Off), PR branch `count-off` stays at **cb171ed52** (not pushed).

| Branch (fork mtlcl410, TEST ONLY, fast-forward pushed 2026-12-21) | Head | Host |
|---|---|---|
| wintest/1936-cr | c5153c85d (cb171ed52 + this commit) | WASAPI |
| wintest/1936-cr-with-1737 | 3458ea3bd (7bd865e84 + c5153c85d, clean merge) | ASIO4ALL (per-exe host profile, Model 12, check 25 PASS first) |

`git fetch fork wintest/1936-cr wintest/1936-cr-with-1737`; check both heads with `git log -1 --format=%H`.

What changed (an established DAW, batch 11 case 11-17: "count-off only during record" is on as found): a new
session (session.new blank/demo, session.close, the first session at launch) starts with `countoff_only_record`
on, so Play starts at once and a record pass counts off. A session opened keeps what it was saved with; a session
saved without the flag (every session saved before) counts off Play too, as it did. Templates keep their flag.

Rules as in pub-windows-plan.md: fresh SOUNDCRAFT_CONFIG_DIR, `--control 0`, no system setting changed, private
target dir (delete it afterwards). JOBS: CARGO_BUILD_JOBS=4 for the build, 2 for tests; never two builds at once.

1. `cargo build --release -p soundcraft`; `cargo test -p soundcraft-engine --lib -- countoff count_off new_sessions`,
   `cargo test -p soundcraft-ui-egui --lib -- count` and `cargo test -p soundcraft-ui-egui --test it countoff`.
   New: `new_sessions_count_off_only_for_recording_and_opened_ones_keep_their_choice`,
   `a_new_session_counts_off_only_for_recording_and_play_counts_off_too_when_asked` (replaces
   `f12_and_play_count_off_too_unless_the_count_off_is_only_for_recording`). Both fail at cb171ed52.
2. Live, on each host, fresh launch (new session), Options > Click and Count Off on (2 bars, 120 BPM), an audio
   track on the loopback input, armed:
   P1 Play from stop: no count-off (`transport.status` counting_off false at once), playback rolls at once.
   R1 Record (Record Ready) then Play: a 2-bar count-off (4 s, 8 clicks captured), then recording; the take starts
   at the insertion point.
   P2 `setup.click_countoff {countoff_only_record:false}`, Play: counts off 4 s again.
   O1 save the session (flag off), reopen it: Play counts off (kept). Optionally open a session saved by an older
   build (no flag): Play counts off.
3. Record xruns and late callbacks. Results to `pt-compare/issues/count-off/1936-b11-results.md`.
