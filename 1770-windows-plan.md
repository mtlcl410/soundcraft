# #1770 merged-main: Windows plan (for the Windows peer; not sent)

Run together with the #1939 plan (1939-windows-plan.md): build #1770 first, then #1939.

## Branch (fork mtlcl410/soundcraft, new, no force)
- `wintest/1770-merged-main` = `37cd30911`: merge of `main` f41069a70 into the PR head bc0974df8. The PR branch `fix/loop-record-passes` is NOT pushed.
- ASIO4ALL needs #1737 to record. There is no separate with-1737 head for #1770: use the #1939 with-1737 head (`wintest/1939-merged-main-with-1737`), which contains this one.

## What changed vs the reviewed head bc0974df
- `main` merged; `finish_recording` (#2277) returns `PlacedRecording`, so "Loop take not placed…" vs "Loop take discarded…" still works.
- A loop take stopped before the middle of pass 1 now also has its file removed when recording finishes (main's unused-take rule); a take whose file can't be read keeps it.
- Loop passes are clips of the recorder's file, loaded the #2499 way: a file of 2^23 samples or more streams after Stop.
- pt-BR / zh-Hans rows dropped (English only); comments reworded. Pass rules unchanged.

## Build / tests
- `cargo build --release -p soundcraft`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test -p soundcraft-engine -p soundcraft-playback -p soundcraft-mix -p soundcraft-ui-egui` (known: toolbar_keyboard_activation, toolbar_fit, the mix cueing flake)

## Hands-on (WASAPI, Model 12; same procedure as at bc0974df)
Mono track, Loop Record on, pre/post-roll on, pre-roll 1 s, selection 2–4 s.
1. Stop at ~30 % of pass 1: no clip, status "Loop take discarded: recording stopped before the middle of the first pass", no undo step, and the take's `.wav` is gone from Audio Files (new).
2. Stop at ~55 % of pass 2: two clips (1.0 and ~0.55 of a pass) on two playlists; the playhead starts at 1.0 s and the passes at 2.0 s (pre-roll once); one Undo removes both.
3. Stop at ~70 % of pass 3: three clips (1, 1, ~0.7).
4. Optional long: loop 0–182 s, stop ~30 s into pass 2: one 182 s clip; the take file stays open by soundcraft.exe after Stop (streams), Save writes 0 audio files.

## Report back
Head SHA, test totals, steps 1–4 PASS/FAIL with numbers, xruns.
