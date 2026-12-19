# #1782 input offsets — Windows plan

Branch: fork `wintest/1782-input-offsets` (stacked on #1736 head `381def189`). Machine: Windows x64,
TASCAM Model 12 (no ADAT, so no digital-vs-analog measurement here; that was done on the Mac UFX).
Scope per our audio test matrix: build/tests, plus a structural check that the offset moves a
take by exactly N samples on ASIO4ALL (with #1737 merged) and on WASAPI.

## 1. Build and tests (branch head as pushed)

```
git fetch fork wintest/1782-input-offsets && git switch --detach FETCH_HEAD
set CARGO_TARGET_DIR=C:\t\1782 & set CARGO_BUILD_JOBS=6
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p soundcraft-engine -p soundcraft-playback -p soundcraft-mix -p soundcraft-ui-egui
```
Known failures: `toolbar_keyboard_activation`, `toolbar_fit`, plus load flakes (re-run once).
New tests to see pass by name: `an_input_offset_moves_only_the_takes_from_its_inputs`,
`takes_with_different_input_offsets_land_each_by_its_own`,
`a_plan_keeps_its_input_offsets_and_an_older_one_has_none`,
`a_take_takes_the_input_offset_of_its_first_input`, `a_negative_input_offset_lengthens_the_punch_tail`,
`the_input_offsets_are_kept_per_machine`, `the_input_offsets_are_set_by_command_and_replaced_whole`,
and the `input_offsets::tests` module.

## 2. ASIO4ALL structural check (test head = this branch + #1737 merged locally)

ASIO4ALL needs #1737's input-first open to place takes at all (see the #1736 notes), so merge
#1737's head into a local test branch (do not push it). Use the per-exe ASIO4ALL profile that has
the Model 12 enabled (check 25 PASS before claiming Model 12).

Loop: the Model 12 loop already used for #1736 (Main out → cable → In 3). Release build.

1. `ui.audio_device` → ASIO, ASIO4ALL v2, 48 kHz, 256.
2. One mono track `cap` on `In 3`, output none, armed; a pulse-train source on Main.
3. Pass A: `ui.audio_device {"input_offsets": []}`; record from 0 for ~4 s; save; note each pulse's
   timeline position (clip start + index in file − clip offset).
4. Pass B: `ui.audio_device {"input_offsets": [{"first": 3, "samples": 480}]}`; same record.
5. Pass C: `{"input_offsets": [{"first": 3, "samples": -480}]}`; same record.
6. PASS when every pulse in B is exactly +480 from A, and in C exactly −480 (allowing only the
   pass-to-pass jitter A already shows between two identical passes; record two A passes first to
   know it). Also a pass with `{"first": 4, "samples": 480}` must leave `In 3`'s take where A put it.
7. Also once: a punch (selection 2.0–3.0 s) with offset −480: the take still covers the whole punch
   (the tail waits the extra 10 ms).

## 3. WASAPI structural check

Same steps 2–6 on WASAPI shared (Model 12). WASAPI reports no output latency, so takes are placed by
the record offset less the delay compensation (#1736); the input offset still must move the take
by exactly N relative to pass A.

## 4. Report

Head SHA, which of the three steps ran, the per-pulse differences (B−A, C−A) for ASIO4ALL and
WASAPI, test results, and anything that failed. No Windows push.
