# Windows steps: ASIO4ALL scenario table (TASCAM Model 12), unattended, three heads

**Goal.** A user can use SoundCraft on ASIO4ALL intuitively, without having to step in by hand again and
again. Every scenario is judged twice:
- on **data** (input live, takes, round trip, resets);
- on **intuitive use** (no manual step, a truthful status line, Record works on the first press).

**TEST ONLY.** Fork branches only. Post nothing to GitHub, open no PR. Report back here only.

## Heads

| Head | Fork branch / ref | Full SHA | What |
|---|---|---|---|
| main | `origin/main` | `bb486228cd02001644ba239c65a0194cd7573851` | baseline. Expected: the input does not come up on ASIO4ALL (the known no-input issue). That is the baseline, not a failure of A/B. main has no `latency` in `ui.audio_device`, so its input-live checks show `n/a` and are judged by the takes. |
| A | `wintest/asio-1737-1775` | `4768f12de0b963a8da0880bfcf029e9b5866d45c` | #1737 + #1775 + the apply-reset follow-up: automatic reopen on a driver reset, also on the input stream |
| B | `wintest/asio-1737-1775-ring` | `2dbd6a47ca11ef8f3006c20cef4f230603b64fff` | A + the #1737 monitor-ring fix (`81dcc8c4`, fork `wintest/1737-ringfix`): the monitor round trip no longer grows after an Apply |
| tools | `wintest/asio-scenarios-steps` | the tip | this file and `wintest-tools/scenarios/` (no Rust change) |

Known risk to watch (found on the Mac, A and B): an automatic reopen that changes the device rate can cause
a **second** reset about 1.1 s later. It lands inside the 10 s guard, so it is `left to the user`.
The harness flags it as an intuitive FAIL (`no-manual-step`), with the log lines.

## Rules

- ASIO4ALL ("ASIO4ALL v2"), profile "Model 12 only / 48 kHz / 256", always through the **fixed ASIO4ALL host path** used in the earlier rounds.
  - Copy each head's ASIO build there; never run ASIO4ALL from another path.
  - Its `restore.ps1` / `verify.ps1` run before and after each head (the runner does this).
- Model 12 analog loop: out 1/2 → SUB OUT L → cable → **ch 3 ("In 3")**.
- Do not change Windows sound settings, the endpoint format, the Model 12 mixer or the ASIO4ALL panel. Do not unplug anything.
- **No manual Reconnect, ever.** No second Apply as a repair, no restart. If the input stays dead, that is the result.
  - S5's two Reconnect clicks are the scenario itself (a user clicking the Playback Engine button). They are not a recovery.
- Judge from data only. The status line is recorded (0.5 / 2 / 5 s after every event) for the intuitive-use column, never as evidence that audio works.

## Environment (PowerShell, once)

```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\asio-scenarios"
$EXE="<the fixed ASIO4ALL host exe>"; $HOSTDIR="<its folder, with restore.ps1 / verify.ps1>"
$R="<results root>\asio-scenarios"
$SRC="<your SoundCraft clone>"; $W="<a work folder for worktrees and target dirs>"
```

The harness uses the Python standard library only (no numpy). S5 clicks the button found by OCR on the
app's own screenshot, so it needs `winocr` and `pillow` in `$py`. They were used in earlier rounds; if
missing: `& $py -m pip install winocr pillow`. Without them S5 is recorded as `HARNESS: no OCR available`.

## 1. Build each head (Developer PowerShell)

```
git -C $SRC fetch origin main
git -C $SRC fetch fork wintest/asio-1737-1775 wintest/asio-1737-1775-ring wintest/asio-scenarios-steps
git -C $SRC worktree add --detach $W\scen-main origin/main
git -C $SRC worktree add --detach $W\scen-A    fork/wintest/asio-1737-1775
git -C $SRC worktree add --detach $W\scen-B    fork/wintest/asio-1737-1775-ring
git -C $SRC worktree add --detach $W\scen-tools fork/wintest/asio-scenarios-steps
```
For each of `main`, `A`, `B`: record `git log -1 --format=%H` and compare it with the table above. Then:
```
cd $W\scen-<head>
$env:CARGO_TARGET_DIR="$W\scen-<head>-asio-target"; cargo build --release -p soundcraft --features asio
```
For **B only** (its ASIO code was never compiled: the ASIO SDK build needs Windows):
```
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
$env:CARGO_TARGET_DIR="$W\scen-B-target"; cargo xtask ci        # expect 7/7 (the Mac: 7/7)
```
- If the feature syntax is refused, use the form of your earlier `--features asio` runs and say which.
- If B's build or clippy fails, keep its output, skip B, and run main and A.

Harness: copy `$W\scen-tools\wintest-tools\scenarios\*` to `$T`.

## 2. Run each head (unattended; about 75 min per head)

For each head, in the order **main, A, B**:
1. Close every SoundCraft.
2. Copy `$W\scen-<head>-asio-target\release\soundcraft.exe` to `$EXE`.
3. Run:
```
& $T\run_head.ps1 -Exe $EXE -Out "$R\<head>" -Label "<head>" -HostDir $HOSTDIR -Smoke "$env:USERPROFILE\sc-smoke\run_smoke_win.py" -Py $py -Lock "$H\audio_lock.py"
```
- If your `audio_lock.py` takes a different argument form, pass `-Lock ""` and hold the lock as for the smoke helpers.
- If `--only 25` is not accepted by your smoke runner, run check 25 the way you ran it in the last round, before and after the head.

What `run_head.ps1` does:
1. Runs `restore.ps1` + `verify.ps1`. If verify fails, it stops: no ASIO4ALL result is valid without the profile.
2. Runs smoke check 25 (the Model 12 is held by ASIO4ALL).
3. Runs the scenarios, each a fresh launch with a fresh config folder: S0 ×3, S1 ×(5 buffers × 3), S2, S3, S4, S5, S7, S6.
4. Runs check 25 again, then restore + verify.
5. Writes `summary.md`.

Per-run output: `<run>\log.txt` (every check as `[PASS|FAIL|INFO] data|intuitive <id>: …`), `result.json`, `app.log`, `<run>.console.txt`.

**Expected time per head:**

| Part | Time |
|---|---|
| profile + check 25 (×2) | ~4 min |
| S0 ×3 | ~2 min |
| S1 ×15 | ~10 min |
| S2 | ~1.5 min |
| S3 | ~1.5 min |
| S4 | ~2 min |
| S5 | ~1.5 min |
| S7 | ~3 min |
| S6 | ~32 min |
| **Total** | **≈ 60 min (allow 75)** |

Three heads ≈ 3–4 h with the builds.

## 3. The scenarios and their pass rules

Signal: −20 dBFS one-sample pulses every 0.5 s from 0.25 s, on their own track to Main. The tracks:
- "monitor" on In 3 at −20 dB with input monitoring on (all scenarios except S0);
- "cap" records In 3.

In a take, each pulse gives two numbers:
- the **placement error**: its timeline position minus the grid;
- the **round trip**: its monitor echo minus the pulse.

Reported latencies are converted to the session rate (48 kHz).

| # | Scenario | Data: pass when | Intuitive use: pass when |
|---|---|---|---|
| S0 | First run: fresh config, no saved settings → one Apply of ASIO4ALL in/out (48k/256) → arm a track on In 3 → Record (2 s), ×3 launches | input live ≤ 3 s after the Apply; the take holds every pulse; placement spread ≤ 2 samples | no manual step; no error text at 2/5 s while the input works; Record works on the first press |
| S1 | Launch with ASIO4ALL saved at 64/128/256/512/1024, 3 launches each | input live ≤ 3 s after the control port is up; 6 s take: every pulse, placement spread ≤ 2, consistent across launches (summary line); every round trip within 1 running buffer of reported in + out | same three |
| S2 | Saved at 256, monitoring: take; Apply ×3 with identical settings 2.5 s apart; take; 12 s later another take | after each Apply the input is live (or auto-recovers) within 2.5 s (the last one within 3 s); the round trips stay within 1 buffer of reported and do not grow beyond the base take + 1 buffer | no `left to the user`; truthful status; Record on the first press |
| S3 | Saved at 48k/256: take; Apply 44.1 kHz; take; Apply 48 kHz; take | auto-recovers each time (live ≤ 3 s); every take has every pulse at the session rate (spacing 24000 samples). If the device refuses 44.1 kHz, it is recorded as INFO `device-rate` (asked vs running) | same three. Watch for the Mac's second reset ~1.1 s after an automatic reopen (`left to the user`) |
| S4 | Saved at 256: take; Apply 64; take; Apply 1024; take; Apply 256; take | auto-recovers; each round trip within 1 running buffer of that setting's reported in + out. ASIO4ALL may keep its own buffer: `buffer` INFO shows asked vs running | same three |
| S5 | Saved at 256: take; "Reconnect audio device" clicked in Playback Engine (a user action, the scenario itself) ×2, a take after each | input live ≤ 3 s after each click; takes as above; round trip within 1 buffer of the base | truthful status; Record on the first press |
| S6 | Saved at 256: 20 min of monitoring, a 6 s take every minute; then one 10 min continuous take | per-minute round trips constant (spread ≤ 1 buffer) and within 1 buffer of reported; the 10 min take has all 1200 pulses; per-minute placement drift ≤ 2 samples; per-minute trip spread ≤ 1 buffer; `xruns` 0 | Record on the first press; no error text |
| S7 | Saved at 256: a base take; then cpu_count − 1 busy worker processes during one 2 min monitored take | every pulse; `xruns` 0; every round trip within ±2 samples of the base (unchanged); late callbacks noted (INFO) | Record on the first press |
| S8 | Unplug and replug the USB | **SKIPPED** (needs hands): steps below, for tonight | |

Every event (Apply, launch, click) logs:
- input live at the end of 5 s, and the first poll it was live;
- the status text at 0.5 / 2 / 5 s;
- the reset lines (`input stream error` / `audio stream error`) and `audio devices opened` lines, with ms after the event;
- the counts of `reopening the devices` (automatic) and `left to the user` (a WARN line).

Intuitive-use rules, applied to every scenario:
1. **No manual step at all** after choosing ASIO4ALL: no Reconnect, no second Apply, no ASIO4ALL panel, no restart.
   - The harness never does any of these.
   - A `left to the user` line, or an input still dead at 5 s, means a user would have to step in.
2. **The status line tells the truth within 2 s.** When the data says the input works (`latency.input` is a number), the status at 2 s and 5 s must not say "unavailable", "Reconnect", "Cannot record", "no audio input", "not available", "stopped providing" or "reopens it in a moment". Stale error text after an automatic recovery is a FAIL.
3. **Record works on the first press** after every event: transport recording, no "Cannot record", a clip with the pulses.
4. **S0** is the first-run case.
5. `summary.md` ends each head with: **"a user would need to intervene: yes/no"**, and where.

## 4. S8 (tonight, hands-on): unplug and replug the USB

Run on A and B only, with the person at the PC (the script waits for Enter at each step):
```
& "$HOSTDIR\restore.ps1"; & "$HOSTDIR\verify.ps1"
& $py $T\scen.py $EXE "$R\<head>\S8" S8
```
1. The app launches with ASIO4ALL saved at 256, monitoring on In 3, and records a base take.
2. Prompt 1: unplug the Model 12's USB cable, then press Enter. It watches 5 s: status, input, the log lines (`audio device reset`, `is unavailable`, `Reopened idle ASIO`).
3. Prompt 2: plug it back in, then press Enter. It watches 10 s, then records a 6 s take on the first press.
- **Pass:** the input comes back with no Reconnect within 10 s (#1775's idle recovery reopens ASIO when the device is back); the status tells the truth within 2 s of the input working; Record works on the first press; the take has every pulse.
- If it never comes back without Reconnect, that is the result: a user would intervene, at the replug.
4. Then `restore.ps1` + `verify.ps1`: ASIO4ALL may forget the Model 12 after an unplug. Verify must pass before any other run.

## 5. Report back

1. The SHAs built; B's `cargo xtask ci` lines, its ASIO-feature test and clippy results.
2. Per head:
   - the two check-25 lines;
   - `summary.md`;
   - the head's verdict line;
   - every `left to the user`, `ERROR`, `panicked` and `Stream reset was requested` line in full.
3. The comparison: main (baseline) vs A vs B, per scenario, in both columns.

Copy `$R` back as `asio-scenarios-win\`. No GitHub writes.
