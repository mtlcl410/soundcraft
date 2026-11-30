# Windows steps: asio-auto (ASIO4ALL on the Model 12 with NO manual step; unattended)

## What this head is

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Code head | `2c73e7cd6b92cacdc504d03f5144f4e24800c6e8` | `wintest/asio-auto` | `wintest/asio-1737-1775` (`4768f12d`: #1737 + #1775 + a387ced2) + the #1737 monitor-ring fix (`wintest/1737-ringfix` `ca10fadd`) + `eef9df17` (this build's fixes) |
| Steps head | the tip of the branch (one commit on the code head) | `wintest/asio-auto-steps` | the code head + one commit that only adds `wintest-tools\` (this file and the quick-gate harness) |

Build from the **steps** branch: its Rust code is the code head's, byte for byte.

**TEST ONLY.** Fork branches only. Never push to them, never open a PR from them, post nothing to GitHub. Report back here only.

**What changed against `asio-1737-1775`:**
1. A device reset that follows SoundCraft's own (re)open is reopened again by itself. The old rule (one automatic reopen per 10 s) left that second reset to the user. Now up to **3 automatic reopens within 10 s**; a 4th reset in that span is left to the user with the status "… It kept asking after SoundCraft reopened it 3 times. Use Reconnect audio device in Setup › Playback Engine." and a WARN `left to the user (it asked again after 3 automatic reopens within 10s)`. Apply and Reconnect start the count again.
2. The monitor ring no longer grows after an Apply (`ca10fadd`; `audio.health` has `input.ring_frames` / `ring_target` / `ring_trimmed`).
3. The status line follows the device: a device error ("… is unavailable … Reconnect …", "No audio input: …") is cleared once the devices open again (Apply, Reconnect, automatic reopen, the input opening later). After an automatic reopen caused by the input it reads "Audio input: “ASIO4ALL v2” asked to be reopened. SoundCraft reopened it."
4. A Record press in the frame between a reset and its reopen reopens first, then records.

New log line per reset (INFO), read by the harness:
`audio device reset: “…” asked to be reopened (on the input|output, N ms after SoundCraft opened the devices[, the driver answering that open]); reopening the devices on the next frame (automatic reopen k of at most 3 within 10s)`.
"N ms" is when the UI handled the reset, not when the driver sent it; the driver's time is the `input stream error` / `audio stream error` line just before.

**Never send a Reconnect** and never open the ASIO4ALL panel. If something stays dead, that is the result (FAIL): record it with the logs and go on.

**PC and cabling** (as before): Windows 11, TASCAM Model 12 over USB; ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256" for the fixed host path `E:\soundcraft2026\asio-host\soundcraft.exe`; **In 3 is the analog loopback** (SUB OUT L → ch 3). Change no Windows sound setting, endpoint format, Model 12 mixer or ASIO4ALL setting. Unplug nothing.

**Results** go to `E:\soundcraft2026\results\asio-auto\`.

**Environment** (one PowerShell for every step):
```
$env:HTTPS_PROXY="http://127.0.0.1:9"; $env:HTTP_PROXY=$env:HTTPS_PROXY; $env:ALL_PROXY=$env:HTTPS_PROXY
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"; $env:SC_BUF="256"
Remove-Item Env:SC_OUT_DEV, Env:SC_IN_DEV, Env:SC_MON_IN -ErrorAction SilentlyContinue
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$T="$H\asio-auto"; $R="E:\soundcraft2026\results\asio-auto"; $EXE="E:\soundcraft2026\asio-host\soundcraft.exe"
```

---

## 1. Build and tests (Developer PowerShell)

```
git -C C:\soundcraft fetch fork wintest/asio-auto-steps
git -C C:\soundcraft worktree add --detach C:\sc\asio-auto fork/wintest/asio-auto-steps
cd C:\sc\asio-auto
git log -1 --format=%H                 # record it; its parent must be the code head
git diff --stat 2c73e7cd6b92cacdc504d03f5144f4e24800c6e8 HEAD   # expect only wintest-tools/ files
$env:CARGO_TARGET_DIR="C:\sc\asio-auto-asio-target"; cargo build --release -p soundcraft --features asio
```
**The ASIO code was never compiled on the Mac** (the ASIO SDK needs Windows). In the ASIO target dir also run, in the form of your earlier `--features asio` runs:
```
cargo test -p soundcraft-playback --features asio
cargo clippy -p soundcraft-playback -p soundcraft-ui-egui --all-targets --features soundcraft-playback/asio -- -D warnings
cargo test -p soundcraft-ui-egui --lib -- reset_tests     # Mac: 12 passed
```
If any build or clippy fails, **stop** and send the full output. `cargo xtask ci` (plain target `C:\sc\asio-auto-target`) can run after the quick gate (step 3); it is not needed for the gate.

**Harness.** Copy `C:\sc\asio-auto\wintest-tools\*` to `$T`. Self-contained (`sclib.py`, `take_place.py`, `asio_gate.py`, `mon_reapply.py`; numpy only).

## 2. Fixed host path and the ASIO4ALL profile

1. Close every SoundCraft.
2. Copy `C:\sc\asio-auto-asio-target\release\soundcraft.exe` to `$EXE`.
3. `E:\soundcraft2026\asio-host\restore.ps1`, then `verify.ps1`. If verify fails, stop and report.

## 3. QUICK GATE FIRST (about 3 minutes): S0 first run, S2 Apply ×3

```
foreach ($r in 1,2,3) { py $H\audio_lock.py $py $T\asio_gate.py $EXE "$R\quick-r$r" s0 s2 }
```
(If your `audio_lock.py` takes another argument form, use the one of the earlier ASIO rounds.)

Each scenario is a fresh launch with a fresh config folder; nothing is clicked.
- **s0 (first run):** default device (WASAPI) at launch; pulse train on its own track to Main; mono track "Gtr" on In 3. **One Apply** `{"system":"ASIO","output":"ASIO4ALL v2","input":"ASIO4ALL v2","sample_rate":48000,"buffer_size":256}`, watched 3 s (every 100 ms: `latency.input`, `device.silent`, `audio.health`, the status line). Then arm Gtr and press **Record once** (no retry), 2 s take.
- **s2 (Apply ×3):** the same setup; three identical Applies, each watched 2.5 s, no wait between; then a 2 s take.

Judged from data (log lines, `latency.input`, the take's pulses, the status line). Lines in `log.txt` / `result.json`:

| Line | PASS when |
|---|---|
| `S0-RESET` (INFO) | resets after the Apply (stream, ms after the Apply), the opens, and how many resets followed SoundCraft's own open |
| `S0-NO-LEFT` | no `left to the user` line |
| `S0-INPUT` | `latency.input` is a number at the end and the output is not silent |
| `S0-STATUS` | input live, and from 2 s after the Apply's reply on, the status line never shows "unavailable", "Use Reconnect", "Reconnect it", "Cannot record" or "No audio input" |
| `S0-TAKE` | ≥ 1 clip on Gtr with ≥ 6 pulses in 2 s, from the **first** Record press |
| `S0-RECORD-STATUS` | no "Cannot record" / "No audio input" after the press |
| `S2-1..3` | after each Apply: input live, no `left to the user` |
| `S2-n-STATUS` | as `S0-STATUS`, per Apply |
| `S2-TAKE` | as `S0-TAKE` |

**The quick gate PASSES only if every line above passes in all three runs.** Expected:
- a reset about 95 ms after each open, on the input;
- one automatic reopen about one frame later; possibly a second one if ASIO4ALL also resets after our reopen (`… the driver answering that open`, `automatic reopen 2 of at most 3`);
- input live; status "Audio input: “ASIO4ALL v2” asked to be reopened. SoundCraft reopened it." or empty; 6–8 pulses.

**Record per Apply:** every `input stream error` / `audio stream error` / `audio device reset` / `audio devices opened` line in full, with its ms after the Apply; the `automatic reopen k` numbers; the status lines seen. **The key question:** how many resets follow one Apply (1 = only the Apply; 2–3 = ASIO4ALL also answers our reopen; 4+ = left to the user, FAIL).

If the quick gate fails: **stop here**, send `$R\quick-r*\` (log.txt, result.json, app.log) back. Do not run step 4.

## 4. Full scenario table (only after the quick gate passes)

Harness: fork `wintest/asio-scenarios-steps` = `50e05c1890ca1400e63ef9fc5bf3cb4f1c4f3ff7` (`wintest-tools/scenarios/`: `scen.py`, `run_head.ps1`, `WINDOWS-STEPS-SCENARIOS.md`; S0–S7 with the data and intuitive-use columns). Follow its `WINDOWS-STEPS-SCENARIOS.md` with **this head as one more head, "auto"** (`$SRC` and `$W` as in that file's environment block):
```
git -C $SRC fetch fork wintest/asio-scenarios-steps
git -C $SRC worktree add --detach $W\scen-tools fork/wintest/asio-scenarios-steps   # skip if it exists
Copy-Item $W\scen-tools\wintest-tools\scenarios\* "$H\asio-scenarios\"
# the exe from step 1 is already at $EXE (the fixed host path)
& "$H\asio-scenarios\run_head.ps1" -Exe $EXE -Out "$R\scenarios\auto" -Label "auto 2c73e7cd" -HostDir E:\soundcraft2026\asio-host -Smoke "$env:USERPROFILE\sc-smoke\run_smoke_win.py" -Py $py -Lock "$H\audio_lock.py"
```
- Its `summary.md` ends with "a user would need to intervene: yes/no". For this head the target is **no** in every scenario.
- Compare with heads A (`4768f12d`) and B (`2dbd6a47`) if those already ran; list every row that differs.
- Its known-risk note ("a second reset about 1.1 s after an automatic reopen is left to the user") is what this head fixes: expect `automatic reopen 2 of at most 3` there instead of `left to the user`.

## 5. Restore and report

1. Close every SoundCraft; `restore.ps1`, `verify.ps1`; record the result.
2. Look only (Cancel, no change): the Model 12 recording and playback endpoints' Default Format must still be 2 channels, 48000 Hz.
3. Report: the steps SHA; build/clippy/test results with `--features asio`; the **quick gate table** (per run, every line, with the reset/open/status sequence); then step 4. Every `ERROR`, `panicked`, `left to the user`, `is not available; using the default` and `Stream reset was requested` line in full.

Copy `E:\soundcraft2026\results\asio-auto\` back as `asio-auto-win\`. No GitHub writes.

## Mac reference (Core Audio, RME UFX, this code head `2c73e7cd`)

- `cargo xtask ci` 7/7; `cargo fmt --check` and `cargo clippy --workspace --all-targets -D warnings` clean; `reset_tests` 12/12.
- Smoke (`~/sc-results4/asio-auto/mac/smoke/`): checks 1–9 and **11 PASS** (11 failed on `asio-1737-1775`), 10/12 SKIP (fields not in this head). Check 11's log: another app sets 44.1k → output reset → automatic reopen 1 → the input of that reopen resets ("the driver answering that open") → automatic reopen 2 → playing; status "Audio input: … asked to be reopened. SoundCraft reopened it." 0.22 s after the first message.
- Check 3 (rate Apply): each rate Apply → input reset → one automatic reopen ~0.5 s later, input live.
