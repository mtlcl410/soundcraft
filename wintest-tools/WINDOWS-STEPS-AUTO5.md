# Windows steps auto5: the asio-auto4 features re-stacked on PR-A

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `a0379302e14ef1fb19da805e8d8e539c61b72358` | `wintest/auto5` | PR-A `d98589af` (#1737 `566e67ef` + #1775 `06aa27c1`, comments-only change since `8c943332`) + the asio-auto2/3/4 features, one commit per future PR (below) |
| Steps head | the tip of this branch | `wintest/auto5-steps` | the code head + one commit that only adds `wintest-tools/` |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**Why this head.** `wintest/asio-auto4` `5b62922c` is a separate stack (on `ca10fadd` + #1775 `a387ced2`). auto5 carries the same features on PR-A's code, so tonight's hands-on results count for the future PR-B..E without a repeat.

Commits on top of PR-A `d98589af`:

| Commit | Future PR | Content |
|---|---|---|
| `36fa2b1b` TEST ONLY | none | the `audio devices opened: …` INFO line (asio-auto `02e2f4e2`; PR-A dropped it; the tools count it) |
| `9c52ed13` | PR-B | input silence: device-wide (`648de8cd` without the rate fallback), `d69caf3f`, `196d00be`, per recorded input (`2a872eeb`) |
| `0db81a0d` | PR-C | the rate fallback (`648de8cd`'s part) + `ed57cef1` |
| `c577df15` | PR-D | log every device trouble (`34116fb3`) |
| `7a814b7c` TEST ONLY | none | `SC_TEST_SILENT_INPUT_RATE` (`762f6d46`); keep it unset |
| `ccee45c4` | PR-E | keep a chosen device that goes away (`da390951`) + auto4's stop-and-watch, "Recording stopped … is disconnected … take kept", launch with the saved device missing |
| `a0379302` | PR-C or its own PR | auto4's 96 kHz input at the output's running buffer + retry after the output (`crates/playback` only) |

**Differences from asio-auto4 `5b62922c`** (everything else is the same code):
- PR-A's code underneath: one reopen path, up to 3 automatic reopens in 10 s, the own-open log tag, "Audio input:" for an input reset, and #1737 `caa2af76`: on ASIO the driver is set to the new rate (a throwaway output) and the devices listed again **before** the input opens first. At 96 kHz on RME the input should now open first (PRA2: 40/40), so auto4's retry-after-output should not fire: `audio input not opened` / `opened right after the output` lines are not expected.
- auto4's item 3 (stale "Cannot record") is PR-A's `input_problem` / `input_back` from `caa2af76`; auto4's copy was dropped (same behaviour).
- No other change: U, 5b, L expect the same texts as in the asio-auto4 steps.

The ASIO-only code was never compiled on the Mac (no ASIO SDK; `x86_64-pc-windows-msvc` clippy without `asio` is clean). A build error there is a real finding: **stop** and send the full output.

**Never send a Reconnect** as a recovery (S5's clicks are the scenario) and never open the ASIO4ALL panel. If something stays dead, that is the result (FAIL): record it with the logs and go on.

**PC and cabling** (as in PRA2): Windows 11. TASCAM Model 12 over USB; ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256" for `E:\soundcraft2026\asio-host\soundcraft.exe`; **In 3 is the analog loopback**; In 1 has nothing plugged in. RME UFX on the **rear** Intel USB port, RME native "ASIO Fireface USB", 48 kHz, RME buffer 256; loopback into **In 5**. Change no Windows sound setting, endpoint format, Model 12 mixer, TotalMix or ASIO4ALL setting.

**Results** go to `E:\soundcraft2026\results\auto5\`.

**Environment** (one PowerShell for every step):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_BUF="256"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN, Env:SC_TEST_SILENT_INPUT_RATE, Env:SC_RATE -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\auto5"; $TS="$H\auto5\scenarios"; $R="E:\soundcraft2026\results\auto5"
$EXE="E:\soundcraft2026\asio-host\soundcraft.exe"; $HOSTDIR="E:\soundcraft2026\asio-host"
$SMOKE="$env:USERPROFILE\sc-smoke\run_smoke_win.py"
function M12 { $env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; $env:SC_ZERO_IN="In 1" }
function UFX { $env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO Fireface USB"; $env:SC_IN="In 5"; $env:SC_ZERO_IN="In 1" }
```

## 1. Build, tests, clippy, ci (Developer PowerShell)
```
git -C C:\soundcraft fetch fork wintest/auto5-steps
git -C C:\soundcraft worktree add --detach C:\sc\auto5 fork/wintest/auto5-steps
cd C:\sc\auto5
git log -1 --format=%H                 # record it
git merge-base --is-ancestor a0379302e14ef1fb19da805e8d8e539c61b72358 HEAD; $LASTEXITCODE   # expect 0
git diff --stat a0379302e14ef1fb19da805e8d8e539c61b72358 HEAD   # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\auto5-asio-target"; cargo build --release -p soundcraft --features asio
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
cargo test -p soundcraft-ui-egui --lib -- reset_tests signal_tests device_return_tests audio_input_tests an_armed_input_that_goes_silent
$env:CARGO_TARGET_DIR="C:\sc\auto5-target"; cargo xtask ci     # expect 7/7 (fmt, clippy, test, doctest, assets, layers, wasm)
```
- If `cargo xtask ci` fails only in `midi::tests::a_virtual_device_is_found_heard_and_followed_when_it_goes_away`, run that test alone (a known flake while another MIDI sender is active) and record both.
- Any other build, clippy, test or ci failure: **stop** and send the full output.

**Harness:** the asio-auto4 tools (`2ad68653`), with `silgate.py` (stricter R: `no-invalid-parameter`, status at 2 s and 5 s) and the UTF-8 `sclib.py` from PRA2 (`a160c891`). **Then lay your locally patched PRA2 tools over it**: `scen.py` (the S5 fix) and `wavio.py`, kept in `E:\soundcraft2026\results\pra\tools`; they are not in this branch.
```
New-Item -ItemType Directory -Force $T, $TS | Out-Null
Copy-Item C:\sc\auto5\wintest-tools\* $T -Exclude scenarios
Copy-Item C:\sc\auto5\wintest-tools\scenarios\* $TS
Get-ChildItem E:\soundcraft2026\results\pra\tools -Recurse -File | Select-Object FullName, Length, LastWriteTime
# copy the patched scen.py and wavio.py onto $TS\scen.py and $TS\wavio.py; keep silgate.py and sclib.py from this branch
```
Report the list of overlaid files (name, size, time).

## 2. Fixed host path and the ASIO4ALL profile
1. Close every SoundCraft. 2. Copy `C:\sc\auto5-asio-target\release\soundcraft.exe` to `$EXE`. 3. `& "$HOSTDIR\restore.ps1"`, then `& "$HOSTDIR\verify.ps1"`. If verify fails, stop and report.

## 3. Unattended, now (no person needed)

### 3a. Quick gate ×3, Model 12
```
M12
foreach ($r in 1,2,3) { & $py $H\audio_lock.py $py $T\asio_gate.py $EXE "$R\quick-r$r" s0 s2 }
Select-String -Path "$R\quick-r*\app.log" -Pattern "audio input silent|delivers only silence|audio output trouble|audio input trouble|is disconnected|is not connected|stopped providing audio|does not run yet"
```
- Pass rules as in asio-auto4 (3/3). Expect **no** grep match (no false silence, no false stop-and-watch).

### 3b. Scenario table without unplugging, Model 12 (about 30 min)
```
M12
& "$TS\run_head.ps1" -Exe $EXE -Out "$R\scenarios\m12" -Label "auto5 a0379302" -HostDir $HOSTDIR -Smoke $SMOKE -Py $py -Lock "$H\audio_lock.py" -Only S0,S1,S2,S3,S3x,S4,S5,S7 -S1Launches 1
```
`run_head.ps1` runs restore + verify and check 25 before and after by itself. No S6, no S8 (S8 is the unplug).

| Run | Expected on auto5 |
|---|---|
| S0 ×3, S1 (64–1024), S2, S4, S7 | no intervention; input live within 3 s; Record on the first press; placement within one buffer of K (PRA2: 639–644) |
| an ASIO4ALL reset after an open | `audio device reset: … (on the input, … the driver answering that open); reopening the devices on the next frame (automatic reopen 1 of at most 3 within 10s)`; never "Reconnect" |
| **S3 rate44100, S3x 44100 (the silence notice)** | PR-B/C: the Model 12 delivers exact zeros at 44.1 kHz; the status says `… delivers only silence at 44.1 kHz (every input exactly zero) …` within 2 s; in S3 SoundCraft goes back to 48 kHz on its own (`… so SoundCraft went back to 48 kHz, where it delivered audio …`), then 12/12; the user's second 44.1 kHz is said, not overruled; a silent take says `… the audio is silent …`. These rows were the expected FAILs on PR-A; they must PASS here (as on `asio-auto2` `196d00be`). |
| S5 | the two Reconnect clicks (the scenario); live after each, takes PASS |
- Grep every `app.log` under `$R\scenarios\m12` for `stopped providing audio|does not run yet|is listed: reopening|is disconnected|is not connected|using the default|left to the user|panicked`: expect **none** (the stop-and-watch must not fire on a healthy device). There is no unattended trigger for the stop-and-watch itself; U tonight is its test.

### 3c. The 96 kHz input on RME native (UFX plugged in, RME buffer 256)
```
UFX; & $py $TS\silgate.py $EXE "$R\ufx-R" R
```
| Check | Pass |
|---|---|
| `R…/no-invalid-parameter` | no `input parameter invalid`, no `audio input not opened` at any rate (96 kHz included) |
| `R…/input-live` | input live within 3 s at every rate |
| `R…/no-cannot-record-2.0s`, `-5.0s`, `/status-truthful` | no "Cannot record" / "No audio input" / "unavailable", **R48000b** included |
| `R…-take/record-first-press`, `/take` | Record on the first press, 12/12 pulses at every rate |
| `R…/device` (INFO) | 96k running **512**; 48k / 44.1k running 256 |
- Grep `$R\ufx-R\app.log` for `audio driver set`, `opened right after the output`, `could not open on the output's device`, `runs at`, `audio device reset`; report every line. `opened right after the output` (auto4's retry) is **not** expected now: report it if it appears.
- **Afterwards set the UFX back to 48 kHz** (the run ends at 48 kHz; check TotalMix shows 48 kHz).

Report 3a–3c to the Mac session as soon as they are done (before the hands-on).

## 4. Hands-on tonight (prepared, NOT run unattended)

Physical steps as in `handson-1202\PEER-BRIEF.md` / `SHEET.md` (unchanged); only the head is auto5. Results under `$OUT="E:\soundcraft2026\results\handson-1202"` as there (subfolders named below). The `$EXE` must be this auto5 ASIO build (§2) for all of U, 5b, L (and S8 if run).

### 4a. U: Model 12, ASIO4ALL, unplug while recording (PR-E stop-and-watch)
```
M12; & $py $TS\silgate.py $EXE "$OUT\m12-U" U
```
Pass as in asio-auto4 5a: `U/stop-said` = `Recording stopped: “ASIO4ALL v2” stopped providing audio at its configured rate. The take is kept up to there. SoundCraft reopens it when it is back.` (no "Reconnect"); `U/take-kept`; `U/back` within 40 s of the replug; `U-take` on cap1 all pulses. While the Model 12 is out, PR-B may also say the input is silent: record it, not a FAIL. Report `stopped providing audio`, `is listed: reopening it`, `does not run yet`, `runs again`, `audio devices opened`, `audio device reset`, any UI hang > 2 s.

### 4b. 5b: UFX, RME native, unplug while recording
TotalMix FX and the RME Settings dialog closed first.
```
UFX; & $py $TS\silgate.py $EXE "$OUT\ufx-U" U
```
`U/stop-said` = `Recording stopped: “ASIO Fireface USB” is disconnected. The take is kept up to there. SoundCraft reopens it when it is back.` (the check accepts the "stopped providing audio" cause: record which); no `using the default`, no ASIO4ALL opened; "is back" after the replug; `U-take` on cap1 all pulses.

### 4c. L: UFX unplugged before launch
```
UFX; & $py $TS\silgate.py $EXE "$OUT\ufx-L" L
```
`L/said` = `Audio device “ASIO Fireface USB” is not connected. SoundCraft opens it when it is back; to use another device, choose it in Setup › Playback Engine.`; `L/no-other-device`; `L/back` within 30 s of the plug; `L-take` Record on the first press, all pulses.

### 4d. S8 (optional): Model 12 unplugged while monitoring, on auto5
```
M12; & $py $TS\scen.py $EXE "$OUT\auto5-S8" S8
```
At each `>>>` prompt: unplug, Enter; plug back, Enter. PASS: `S8-replug` within 10 s; `S8-take` Record on the first press, 12/12, placement within one buffer of K. On auto5 (unlike PR-A) PR-B should say the input is silent within ~2 s of the unplug (ASIO4ALL keeps calling back with zeros): record the status text and time; a stop-and-watch line instead is also a valid outcome to record.

## 5. Restore and report
1. Close every SoundCraft; `restore.ps1`, `verify.ps1`; record the result.
2. Report: the steps SHA; exe SHA-256; build/clippy/test/ci results; the overlaid tool files; 3a table + grep; 3b summary (`summarize.py`) and grep; 3c rows and log lines; per hands-on item the `[PASS]/[FAIL]/[INFO]` lines and the log lines listed above in full.

## Mac reference
At `a0379302` (and at each commit from `36fa2b1b` to `ccee45c4`: clippy -D warnings and the ui-egui/playback lib tests): `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo clippy -p soundcraft-playback --all-targets --target x86_64-pc-windows-msvc -D warnings` clean; `cargo xtask ci` 7/7. Unit and app-level tests only; nothing on this head has run on hardware.
