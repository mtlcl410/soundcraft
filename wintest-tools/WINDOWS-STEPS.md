# Windows steps: fix-1963-silent (WASAPI Exclusive output that does not keep up is reopened at the driver's buffer)

## Round 2 (a2e67451): only the launch status
Round 1 (`ddbb5d80`) passed everything except: at **launch** with Exclusive saved (RME 256, ask 64) the status line was empty at
2 s and 5 s. Cause: the desktop app replaced the whole UI state (the status included) with the saved preferences after the
output had been noted. `a2e67451` adds `SoundApp::set_preferences`, which says the output's status again; the launch uses it
(test `the_pace_status_shows_at_launch_and_stays`, which failed with the old assignment).

**Run only:** §1 (build, tests, ci), then with the RME buffer at **256**: `App "A2-rme256-ask64-1" 64; App "A2-rme256-ask64-2" 64`
and `App "A2-rme256-ask256" 256`; on the Model 12 (if at hand) one `App` at 64 with its endpoint names, as the no-false-alarm check.
Pass: the **launch** `[2s]` and `[5s]` status is the pace text (ask 64) / not about pace (ask 256, Model 12); the apply rows as in
round 1. Everything below is round 1, unchanged.

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `a2e67451f2acb82244d85591855168fc538fe59e` | `fix-1963-silent` | #1963 head `7beb8952` + `ddbb5d80` (the pace fix) + `a2e67451` (the status at launch); meant for #1963 once approved |
| Steps head | the tip of this branch | `wintest/fix-1963-silent-steps` | the code head + `wintest-tools/` only |

Build from the **steps** branch: its Rust code is the code head's, byte for byte. **No diag in this build** (`SC_WASAPI_DIAG` does nothing here).

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**What changed against `7beb8952`.** The diag probe (wintest/1963-diag) showed: RME buffer 256, ask 64 → 144 frames, the driver
signals only every 5.33 ms (its own 256 frames), 144 frames go out per event, so the output advances at 0.56 × the rate and
nothing plays. Now an exclusive **output** first plays silence for ≈0.3 s (after 3 warm-up passes) and measures the frames handed
out against QPC. Below 0.9 × the rate it is closed and reopened at the smallest period at or above the driver's (event interval
× rate: 256 here), up to the default period, and measured again.
- Log (WARN): `WASAPI exclusive: “…” at 144 frames plays only 0.56 × the rate (the driver signals every 5.33 ms = 256 frames,
  its own buffer); reopening at 256 frames`, then `… keeps up at 256 frames (1.00 × the rate)`. The earlier
  `runs at 144 frames, not the 64 chosen` WARN stays.
- Status: `“喇叭 (RME Fireface UFX)” plays only every 5.3 ms in Exclusive mode, so 144 samples could not keep up; it now runs at
  256 samples. To use a smaller buffer, lower the interface's own buffer (its control panel).` Shown after an Apply **and now
  also at launch** with the settings saved.
- `ui.audio_device` → `device.exclusive_pace` and `audio.health` → `exclusive_pace`: `{slow_frames: 144, event_interval_ms: 5.3,
  ratio: 0.563, running: 256, keeps_up: true}`; `null` when the output kept up. `buffer_running` 256; the Playback Engine note
  `The device runs at 256 samples, not 64.`
- The input opens at the output's running buffer (unchanged rule), so 256 too.
- `wasapi_latency` prints `render: did not keep up at 144 frames (…); reopened at 256 frames (keeps up: true)`.
- Every exclusive output open now takes ≈0.3–0.4 s longer (the check). A healthy one (RME 64, the Model 12) must show **no**
  pace WARN, `exclusive_pace: null` and an unchanged status.

**PC and cabling** (as for the diag): Windows 11; RME UFX on the **rear** Intel USB port; the loop **Main → Out 2 → In 5** (look
only). Change no Windows sound setting, endpoint format or TotalMix setting. **Only the RME buffer changes, by hand (§4).** Close
every SoundCraft and anything else that may hold the UFX.

**Results** go to `E:\soundcraft2026\results\fix-1963\`.

## 1. Build, tests, ci (Developer PowerShell)
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
Remove-Item Env:SC_WASAPI_DIAG -ErrorAction SilentlyContinue
git -C C:\soundcraft fetch fork wintest/fix-1963-silent-steps
git -C C:\soundcraft worktree add --detach C:\sc\fix-1963 fork/wintest/fix-1963-silent-steps
cd C:\sc\fix-1963
git log -1 --format=%H                 # record it
git merge-base --is-ancestor a2e67451f2acb82244d85591855168fc538fe59e HEAD; $LASTEXITCODE   # expect 0
git diff --stat a2e67451f2acb82244d85591855168fc538fe59e HEAD   # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\fix-1963-target"
cargo build --release -p soundcraft
cargo build --release -p soundcraft-wasapi-host --example wasapi_latency --example wasapi_probe
cargo test -p soundcraft-wasapi-host
cargo test -p soundcraft-ui-egui --lib -- pace audio_health
cargo clippy -p soundcraft-wasapi-host -p soundcraft-playback -p soundcraft-ui-egui --all-targets -- -D warnings
cargo xtask ci     # expect 7/7
```
- Mac: `soundcraft-wasapi-host` 30 + 5 tests (6 new in `pace`); ui-egui `pace_tests` 2 + `audio_health_reports_an_exclusive_output_reopened_for_pace`; ci 7/7.
- **The pace check and the reopen are Windows-only code, compiled on the Mac for msvc but never run.** Any build, clippy, test or
  ci failure: **stop** and send the full output.

```
$R="E:\soundcraft2026\results\fix-1963"; New-Item -ItemType Directory -Force $R | Out-Null
$EXE="C:\sc\fix-1963-target\release\soundcraft.exe"
$L="C:\sc\fix-1963-target\release\examples\wasapi_latency.exe"
$py="$env:USERPROFILE\sc-venv\Scripts\python.exe"; $T="C:\sc\fix-1963\wintest-tools"
$env:SC_OUT_DEV="喇叭 (RME Fireface UFX)"; $env:SC_IN_DEV="Analog (5+6) (RME Fireface UFX)"; $env:SC_RATE="48000"
function Probe($name, $buf, $cap) { & $L --render "喇叭 (RME Fireface UFX)" --capture "Analog (5+6)" --mode exclusive --render-buffer $buf --capture-buffer $cap --in-channel 1 --clicks 16 --seconds 10 > "$R\$name.txt" 2>&1 }
function App($name, $buf)   { & $py $T\pace1963.py $EXE "$R\$name" $buf }
```
The probe opens its capture **first** at its own `--capture-buffer` (it has no "input at the output's buffer" rule, the app has):
so the ask-64 runs give the capture 256 (`$cap`), as the app's input gets after the reopen. Use the exact endpoint names the diag run used (render `喇叭 (RME Fireface UFX)`, capture `Analog (5+6)` ch 1 = In 5); if a name
differs, take it from `ui.audio_device {"list": true}` or `wasapi_probe`. `pace1963.py` runs each buffer twice: **launch** (saved
Exclusive settings) and **apply** (launch in Shared, then one `ui.audio_device` Apply to Exclusive), each with the status and the
replies at 2 s and 5 s.

## 2. What each case must show
| Case | Pass |
|---|---|
| RME 256, ask 64 (probe) | `render: … buffer 144 …` is gone: the `render:` line says `buffer 256`, then `render: did not keep up at 144 frames (0.5x × …, an event every 5.3x ms); reopened at 256 frames (keeps up: true)`; **`In 1:` (= In 5) 16/16 clicks** |
| RME 256, ask 64 (app, launch and apply) | at 2 s **and** 5 s: `buffer_running` 256, `exclusive_pace` = `health_pace` = `{slow_frames 144, event_interval_ms ≈5.3, ratio ≈0.56, running 256, keeps_up true}`, status = the text above (with the device's name); log: the `runs at 144 …` WARN, the `reopening at 256` WARN and `keeps up at 256` WARN |
| RME 256, ask 256 (probe, app) | 16/16; `exclusive_pace` null; no pace WARN; status not about pace |
| RME 64, ask 64 (probe, app) | 16/16; `buffer_running` 144; `exclusive_pace` null; **no** pace WARN (no false alarm) |

## 3. Runs, RME buffer 256 (hands-on: check the Fireface USB Settings say 256)
```
Probe "P-rme256-ask64-1" 64 256;   Probe "P-rme256-ask64-2" 64 256
Probe "P-rme256-ask256-1" 256 256; Probe "P-rme256-ask256-2" 256 256
App "A-rme256-ask64-1" 64;    App "A-rme256-ask64-2" 64
App "A-rme256-ask256-1" 256;  App "A-rme256-ask256-2" 256
```

## 4. Runs, RME buffer 64 (hands-on: set Buffer Size to 64, wait 5 s)
```
Probe "P-rme64-ask64" 64 64
App "A-rme64-ask64" 64
```
Then **set the RME buffer back to 256** (hands-on).

## 5. Report
Copy `E:\soundcraft2026\results\fix-1963\` back as `fix-1963-win\`. In the report:
1. The steps SHA; build / test / clippy / ci results.
2. Per probe run: the `render:` and `capture:` lines, the `did not keep up` line if any, `In 1:` (= In 5; clicks found/sent,
   offset), the glitch line.
3. Per app run: the `SUMMARY launch …` and `SUMMARY apply …` lines, and from each `log.txt` the `[2s]`/`[5s]` lines and every `LOG`
   line (all `WASAPI exclusive` lines). Report the `Apply took … s` line (the check adds ≈0.3–0.4 s; flag anything over 2 s).
4. Any `ERROR`, `panicked`, `did not open`, `did not keep up at any period`, `no larger period is left`.

No GitHub writes.

## Mac reference
At `ddbb5d80`: `cargo fmt --check`; `cargo clippy -p soundcraft-wasapi-host -p soundcraft-playback --all-targets --target
x86_64-pc-windows-msvc -- -D warnings` clean; `cargo xtask ci` 7/7 (`~/sc-results4/asio-auto4/ci-fix-1963.log`). Unit tests use a
fake clock (`pace::tests`: the UFX case 144 per 256-frame event → slow, driver 256, said under 0.5 s; 256/144/480/32 at their rate →
keeps up; no events → slow after 1 s; `next_buffer` → 256, capped at the default). `pace1963.py` was only syntax-checked.
