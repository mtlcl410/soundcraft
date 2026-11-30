# Windows steps: #1737 with the monitor-ring fix (ASIO4ALL scenario table, WASAPI smoke; unattended)

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `ca10fadddd599078915fbdaf5d187f93bba3368b` | `wintest/1737-ringfix` | #1737 (`e58a5b1b`, fork `work/g01-monitor`) + the monitor-ring fix `81dcc8c4` + a docs-only commit |
| Steps head | the tip of the branch (one commit on the code head) | `wintest/1737-ringfix-steps` | the code head + one commit that only adds `wintest-tools\` (this file and the harness) |
| Old #1737 (control) | `e58a5b1b6744833ac444a362b013201730b6bba2` | `work/g01-monitor` | the PR head without the fix, for step 6 |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only. This is not the `wintest/asio-1737-1775*` head (another session's): do not mix their folders or results.

**Why.** On the Mac, #1737 (input opens before the output) made the monitor round trip equal the interface's input + output latency at launch, but after an identical Playback Engine Apply while monitoring, it grew by 8–28 buffers and stayed there. Cause: the input runs while the output is still opening (about 0.5 s on an Apply), and the monitor ring (`InputRing`, `crates/playback/src/record.rs`) never dropped that backlog while a track monitored. The fix keeps the ring at a target depth, as a jitter buffer does:
- target = what one output callback reads (one buffer, in input frames) + 1 frame (the reader interpolates toward the next frame);
- the output's first callback that reads drops the oldest frames beyond the target;
- after that, if the fewest frames buffered at a callback's start stay more than half a buffer above the target for 100 ms, the excess is dropped (an input faster than the output); jitter between separate input and output threads (WASAPI) is left alone;
- takes come from their own queue and keep every frame.

It is visible in `audio.health`: `input.ring_frames` (buffered at the last callback's start), `input.ring_target`, `input.ring_trimmed` (frames dropped since the input opened). A trim of more than two buffers is logged: at INFO when the output starts reading (`monitor input was N frames behind when the output started …`), and once as a WARN while monitoring runs (`monitor input was N frames behind …; dropped to keep monitoring latency at …`).

**The question.** On ASIO4ALL (TASCAM Model 12), does the monitor round trip equal the reported input + output latency (within one buffer) in every scenario: at launch, after Applies, buffer and rate changes, a Reconnect, 10 minutes, and under load? And on WASAPI, is the smoke the same as #1737 before the fix?

**The ASIO4ALL input-drop rule.** #1775 (automatic reopen on a driver reset) is **not** in #1737. On ASIO4ALL, a reset request about 95 ms after an open drops the input that opened first; record then fails until one Reconnect. So the harness may send **exactly one** manual Reconnect per launch, only when the input is found dead before a pass (`latency.input` not a number). It is logged as `MANUAL-RECONNECT 1 of 1`. A dead input with none left is logged as `INPUT-DEAD` and that pass is recorded as it is (no clip or no echo): that is a result, not a harness fault. Scenario `e` sends its own Reconnects (they are the scenario, logged as `reconnect (scenario)`), and they do not count against the allowance.

**PC and cabling** (as in the earlier ASIO rounds):
- Windows 11, TASCAM Model 12 over USB.
- ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256", kept for the fixed host path `E:\soundcraft2026\asio-host\soundcraft.exe`.
- **In 3 is the analog loopback** (Model 12 SUB OUT L → cable → ch 3).
- Do not change Windows sound settings, the endpoint format, the Model 12 mixer or the ASIO4ALL panel. Do not unplug anything.

**Results** go to `E:\soundcraft2026\results\1737-ringfix\`.

**Every app launch:** the harness sets `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` = `http://127.0.0.1:9` for the app itself (keeps the update check away). Set the same three in the PowerShell that runs the smoke:
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\1737-ringfix"; $R="E:\soundcraft2026\results\1737-ringfix"; $EXE="E:\soundcraft2026\asio-host\soundcraft.exe"
```

---

## 1. Build and tests (Developer PowerShell)

```
git -C C:\soundcraft fetch fork wintest/1737-ringfix-steps work/g01-monitor
git -C C:\soundcraft worktree add --detach C:\sc\1737-ringfix fork/wintest/1737-ringfix-steps
cd C:\sc\1737-ringfix
git log -1 --format=%H                                       # record it; its parent must be the code head
git diff --stat ca10fadddd599078915fbdaf5d187f93bba3368b HEAD                              # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\1737-ringfix-target";      cargo xtask ci     # expect 7/7
$env:CARGO_TARGET_DIR="C:\sc\1737-ringfix-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
$env:CARGO_TARGET_DIR="C:\sc\1737-ringfix-target";      cargo build --release -p soundcraft
```
If the feature syntax is refused, use the form of your earlier `--features asio` clippy runs and say which. **If any build, test or clippy fails, stop and send the full output.**

Targeted tests (first target dir); Mac counts in brackets:
```
cargo test -p soundcraft-playback --lib -- ring_tests the_output_trims_a_monitor_backlog     # [13]
```
Record the counts and the seven `ok`/`FAIL` lines of `cargo xtask ci`. If `cargo xtask ci` fails only in `midi::tests::a_virtual_device_is_found_heard_and_followed_when_it_goes_away`, run that test alone (a known flake while another MIDI sender is active) and record both.

The control build (old #1737, for step 6 only):
```
git -C C:\soundcraft worktree add --detach C:\sc\1737-old e58a5b1b6744833ac444a362b013201730b6bba2
cd C:\sc\1737-old; $env:CARGO_TARGET_DIR="C:\sc\1737-old-asio-target"; cargo build --release -p soundcraft --features asio
```
If you still have an ASIO build of `e58a5b1b` from an earlier round, reuse it and say which.

**Harness.** Copy `C:\sc\1737-ringfix\wintest-tools\*` to `$T`. It is self-contained (`mon_ring.py` needs numpy, Pillow and `winocr`, already in your venv for the smoke; `run_scenarios.ps1` runs the table). `mon_ring.py` judges from data: the take, `ui.audio_device`'s `latency`, `audio.health`, and the app log.

## 2. Fixed host path and the ASIO4ALL profile

1. Close every SoundCraft.
2. Copy `C:\sc\1737-ringfix-asio-target\release\soundcraft.exe` to `$EXE`.
3. `E:\soundcraft2026\asio-host\restore.ps1`, then `verify.ps1`. If verify fails, stop and report: no ASIO step below is valid without it.

## 3. Smoke on ASIO4ALL, with check 25 (the Model 12 claim)

```
& $py $env:USERPROFILE\sc-smoke\run_smoke_win.py $EXE $R\smoke-asio --system ASIO --device "ASIO4ALL" --name "1737-ringfix ASIO4ALL"
```
- Record the full PASS/FAIL table, and compare it with #1737's (`e58a5b1b`) last ASIO4ALL table; list every check that differs.
- Write "Model 12" for ASIO4ALL only if **check 25 PASSES** in this run and again in step 5. Otherwise write "ASIO4ALL (device not verified)" and say which device ASIO4ALL used.
- Copy every `monitor input was`, `input stream error`, `audio stream error` and `audio devices opened` line from the smoke's app logs into `steps.txt`, with its check.

## 4. THE SCENARIO TABLE on ASIO4ALL

```
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"
$env:SC_PRECONFIG="1"; $env:SC_RECONNECTS="1"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV -ErrorAction SilentlyContinue
& $T\run_scenarios.ps1 -Exe $EXE -Out $R\asio
```
If your `audio_lock.py` takes a different argument form, edit the one `& $py $H\audio_lock.py …` line in `run_scenarios.ps1` and say so. `SC_PRECONFIG=1` writes the device into the fresh config's `ui.json`, so ASIO4ALL opens at launch (no Apply from the default WASAPI device first).

Each run (one launch): a monitor track on In 3 at −20 dB with input monitoring on, a `cap` track recording In 3, 5 pulses at −20 dBFS on Main 1 s apart; one row per pass in `result.txt`.

| Scenario | Launches | Cases |
|---|---|---|
| a. launch | 64 / 128 / 256 / 1024, ×3 each | `base` |
| b. identical Apply while monitoring, ×3 in a row | 64 / 128 / 256 / 1024 | `base reapply reapply reapply` |
| c. buffer change | 256, ×2 | `base buf:64 buf:1024` (256 → 64 → 1024) |
| d. rate change | 256 | `base rate:44100 rate:48000` (48 → 44.1 → 48) |
| e. Reconnect | 256 | `base reconnect reconnect` |
| f. 10 minutes of monitoring | 256 | `base`, then 10 × (`wait:47`, `base`): a pass about every minute |
| g. heavy load | 256 | `--heavy=16 base reapply`: 16 stereo tracks, each through room and plate reverb, 7-band EQ and compressor, plus a busy Python loop per core − 2 during the passes |

ASIO4ALL's profile is fixed at 256, so 64/128/1024 may run at 256: each row records `buf` (`buffer_running`). Judge each row against **its own** `reported` (input + output, re-read after every reopen).

Per row, record: scenario, buffer asked / running, rate, `reported`, the 5 `trips`, `added` (trip − reported), `input_live`, `health.input` (`ring_frames`, `ring_target`, `ring_trimmed`), and whether a `MANUAL-RECONNECT` or `INPUT-DEAD` came before it. `result.txt` also has the `log:` lines (opens, resets, trims) between passes.

How to read it:
- **PASS** for a row: every trip within one buffer of `reported` (|added| < buffer_running), and `ring_frames` = `ring_target` (or within one buffer).
- A constant `added` on **every** row (the same at launch and after reopens) is ASIO4ALL's under-report of the Model 12's converters, not the ring. Say so and judge rows by `added` minus that constant.
- **The fix fails** if any row after a reopen (`reapply`, `buf:`, `rate:`, `reconnect`) has `added` whole buffers above the launch rows, as #1737 did on the Mac (+8 to +28 buffers), or if `ring_frames` stays above `ring_target` by more than a buffer.
- `INPUT-DEAD` rows: report them as the #1775 input drop (expected without #1775 after the allowance is used), not as a fix failure. Say how many rows were lost this way per scenario.

## 5. Check 25 again, restore and verify

1. Close every SoundCraft.
2. `& $py $env:USERPROFILE\sc-smoke\run_smoke_win.py $EXE $R\smoke-asio-after --system ASIO --device "ASIO4ALL" --only 25`.
3. `restore.ps1`, then `verify.ps1`. Record both.

## 6. Control: old #1737 on ASIO4ALL (scenario b only)

1. Copy `C:\sc\1737-old-asio-target\release\soundcraft.exe` to `$EXE`; `restore.ps1`, `verify.ps1`.
2. Same environment as step 4: `& $T\run_scenarios.ps1 -Exe $EXE -Out $R\asio-old -Only b`.
3. Old #1737 has no `input` in `audio.health` (the field is `null`): expected. Report its `added` per pass next to the fixed head's.
4. Copy the fixed head's exe back to `$EXE`, `restore.ps1`, `verify.ps1` (the next session expects the fixed head there).

## 7. WASAPI smoke

The WASAPI build (`C:\sc\1737-ringfix-target\release\soundcraft.exe`), no host-path copy, no check 25:
```
& $py $env:USERPROFILE\sc-smoke\run_smoke_win.py C:\sc\1737-ringfix-target\release\soundcraft.exe $R\smoke-wasapi --system WASAPI --device "Model 12" --name "1737-ringfix WASAPI"
```
- Record the full table and compare with #1737's (`e58a5b1b`) last WASAPI table; list every check that differs.
- On WASAPI the input does not open first (input-first is ASIO and Core Audio only), so the ring's first trim happens when the input opens on the first monitor or record. Copy every `monitor input was` line from the app logs; a WARN one is a finding (the ring was trimmed while monitoring ran on WASAPI, where the separate input and output threads must be left alone).
- Look only (Cancel, no change): Sound › Recording › 麥克風 (Model 12) › Advanced › Default Format. If it shows 3 or more channels, also run step 4's scenarios `a` and `b` with `$env:SC_SYSTEM="WASAPI"; $env:SC_OUT_DEV="喇叭 (Model 12)"; $env:SC_IN_DEV="麥克風 (Model 12)"; $env:SC_IN="In 3"; $env:SC_RECONNECTS="0"` into `$R\wasapi` (names as `ui.audio_device {"list": true}` gives them). At 2 channels (as left on 2026-11-29), In 3 cannot open in Shared mode: write "WASAPI monitor table not measurable without changing the endpoint (user decision)".

## 8. End state

1. Close every SoundCraft.
2. `restore.ps1`, then `verify.ps1`.
3. Look only (Cancel, no change): the recording and playback endpoints of the Model 12 must still be **2 channels, 48000 Hz**. Record what they show.

## 9. Report back

- The steps SHA; the seven `cargo xtask ci` lines; the ASIO-feature test and clippy results; the targeted test count.
- The ASIO4ALL smoke table, check 25 before and after, the device claim; the differences from #1737's table.
- **The scenario table (step 4), first:** one row per pass as listed in step 4, with PASS/FAIL per row, then per scenario. Every `MANUAL-RECONNECT` and `INPUT-DEAD` with its scenario and the log lines around it.
- The control (step 6) next to scenario b.
- The WASAPI smoke table and the differences; the endpoint channel count.
- Every `ERROR`, `panicked`, `monitor input was` (WARN), `is not available; using the default` and `Stream reset was requested` line in full.

Copy `E:\soundcraft2026\results\1737-ringfix\` back as `1737-ringfix-win\`. No GitHub writes.

## Mac reference (Core Audio, RME UFX, Out 3 → In 5, the code head)

Run 2026-12-01 at `81dcc8c4` (the code of `ca10fadd`), each launch under the UFX lock, proxy env set. Round trip in samples (measured − reported in brackets):

| Scenario | 64 | 128 | 256 | 1024 | Ring after the pass (frames / target) | Trimmed when the output started |
|---|---|---|---|---|---|---|
| a. launch (3 launches; 8 at 1024) | 239 ×15 (+0) | 367 ×15 (+0) | 623 ×15 (+0) | 2159 ×40 (+0) | = target (65/129/257/1025) | 0 |
| b. identical Apply ×3 while monitoring | 239 ×15 (+0) | 367 ×15 (+0) | 623 ×15 (+0) | 2159 ×15 (+0) | = target | 1535–1919 / 1919 / 1791–2047 / 2047 per Apply |
| c. buffer 256 → 64 → 1024 (×2) | 239 ×10 (+0) | — | 623 ×10 (+0) | 2159 ×10 (+0) | = target | 1471–1791 / 2047 |
| d. rate 48 → 44.1 → 48 (Reconnect after each rate Apply, see below) | 48 k: 239 ×10 (+0); 44.1 k: not readable | — | 48 k: 623 ×10 (+0); 44.1 k: not readable | — | = target, also at 44.1 k | 1023–3775 |
| e. Reconnect ×2 | 239 ×15 (+0) | — | 623 ×15 (+0) | — | = target | 1599–1663 / 2047–10751 |
| f. 10 min of monitoring, a pass each minute | 239 ×55 (+0) | — | — | — | 65 / 65, trimmed 0 for 10 min | 0 |
| g. 16 tracks × 4 inserts + 12 busy cores, then Apply | 239 ×10 (+0) | — | 623 ×10 (+0) | — | = target | 1727 / 2047 |

Before the fix (`e58a5b1b`, overnight 2026-11-30, `../measure/mac-table.md`): launch 1024 correct in 4 of 11 launches (+1 or +2 buffers otherwise); after one identical Apply +27–28 buffers at 64, +15–28 at 128, +8–12 at 256, +2 at 1024. The trims above match: 1791 frames at 64 = the old 2030 − 239.

**d (rate change):** #1737 does not include #1775, so a rate Apply drops the input that opened first ("input stream error: Device sample rate changed"). Without a Reconnect, both rate passes recorded nothing (`mac-d-rate-noreconnect/`), the same as #1737 before the fix (smoke check 3). The rerun allowed one Reconnect (PE button) after each rate Apply, recorded as `MANUAL-RECONNECT`. At 44.1 kHz the session stays at 48 kHz and resamples, so the take smears the single-sample pulses: no or one echo found. The ring was at its target there. Back at 48 kHz: exact.

**Logs:** the only WARN lines are the update check (proxy) and, in d, the rate-change input error. No `monitor input was … behind` WARN (no trim while monitoring ran) anywhere. Each reopen logged one INFO trim line.

**Full smoke** (`smoke-mac/results.txt`): 10 PASS, 2 SKIP. Same as `e58a5b1b` on 2026-11-29: check 7 +0 at 64/256; placement −1 / +99 / −49; loop −1; 11 PASS through the PE button.

**Tests:** fmt; clippy -D warnings (macOS, and `--target x86_64-pc-windows-msvc` for playback); `cargo xtask ci` 7/7. New tests, written to fail first (`tests-before-fix.txt`): backlog trimmed to target (64/256/1024, also 2 × 512 blocks); drift ≈1000 ppm stays within one buffer of the target; jitter (WASAPI-like periods) is never trimmed; a take keeps every frame while the monitor is trimmed; the callback trims a backlog to one buffer (`the_output_trims_a_monitor_backlog_to_one_buffer`, fails without the `settle` call).

Full table: `~/sc-results4/overnight-1130/1737-ringfix/mac-table.md`.
