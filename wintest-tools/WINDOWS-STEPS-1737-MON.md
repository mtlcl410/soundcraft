# Windows steps: #1737 monitoring latency at its final head (input-first), ASIO4ALL and WASAPI

| | Full SHA | What |
|---|---|---|
| #1737 head | `e58a5b1b6744833ac444a362b013201730b6bba2` | fork `work/g01-monitor`: open the input before the output (ASIO and Core Audio only) |
| Control | `f5944558a01b05398a36a7375027209d4b617909` | fork `work/g01-record-placement` (#1736): #1737's base. It has #1735's `latency` field but not input-first, so it isolates #1737's own change |
| main | `bb486228cd02001644ba239c65a0194cd7573851` | `origin/main` on 2026-11-30 (no `latency` field) |

PC: Windows 11, TASCAM Model 12 over USB, ASIO4ALL v2 2.22, profile "Model 12 only / 48 kHz / 256" kept for the fixed host path `E:\soundcraft2026\asio-host\soundcraft.exe`. Loop: Model 12 SUB OUTPUT L → cable → ch 3 input (LIVE) → In 3 (as cabled 2026-11-29; look only). Results to `E:\soundcraft2026\results\1737-monitor-latency\`.

**Unattended.** Control port only (`--control 0`). Do not change Windows sound settings, the endpoint format, the Model 12 mixer or the ASIO4ALL panel. No GitHub writes; report back only.

**Question.** Pro Tools (Reference Guide p. 784): monitoring latency follows the H/W buffer, i.e. the round trip is the interface's input latency + output latency. #1737 claims that opening the input before the output makes SoundCraft's software monitor reach that (the input callback runs before the output callback in each cycle, so the output plays the input of the same cycle). The code does not enforce the callback order: it only opens the streams in that order, and only for `host` "ASIO" or "CoreAudio" (`in_open_order` in `crates/playback/src/devices.rs`). So:
- **ASIO4ALL**: expect #1737 = reported input + output latency (added 0); control and main = one buffer more. Anything else is a finding.
- **WASAPI**: #1737 does nothing here by design (input-first is off). Expect all three heads equal.

Mac result for comparison (Core Audio, RME UFX, same scripts; table in `~/sc-results4/overnight-1130/measure/mac-table.md`): at launch #1737 = Core Audio input + output exactly at 64/128/256 (35/35 trips each), but only 4 of 11 launches at 1024 (others +1 or +2 buffers); after an identical Apply with monitoring on, #1737 adds 27–28 buffers at 64, 15–28 at 128, 8–12 at 256, 2 at 1024. main and the control: always exactly +1 buffer, also after the Apply.

## 1. Build (Developer PowerShell)

```
git -C C:\soundcraft fetch origin main
git -C C:\soundcraft fetch fork work/g01-monitor work/g01-record-placement
git -C C:\soundcraft worktree add --detach C:\sc\mon-1737 e58a5b1b6744833ac444a362b013201730b6bba2
git -C C:\soundcraft worktree add --detach C:\sc\mon-1736 f5944558a01b05398a36a7375027209d4b617909
git -C C:\soundcraft worktree add --detach C:\sc\mon-main bb486228cd02001644ba239c65a0194cd7573851
foreach ($h in "1737","1736","main") {
  git -C C:\sc\mon-$h log -1 --format=%H
  cd C:\sc\mon-$h
  $env:CARGO_TARGET_DIR="C:\sc\mon-$h-target";      cargo build --release -p soundcraft
  $env:CARGO_TARGET_DIR="C:\sc\mon-$h-asio-target"; cargo build --release -p soundcraft --features asio
}
```
Check each printed SHA against the table. A build failure: stop and send the full output.

## 2. Helper

Use your Windows twin of `mon.py` (WINDOWS.md §1 edits: `SC_SYSTEM`, `SC_DEV`, `SC_IN`, helper path). One change for this run only, if your twin lacks it: after the first `ui.audio_device` call, also log `device.buffer_size`, `device.buffer_running` (if present) and the `latency` object, so we know the buffer the driver actually ran (ASIO4ALL may keep its panel's 256 whatever is asked). Say in `steps.txt` that you made it.

Each `mon.py` run: fresh config, 5 pulses at −20 dBFS on Main 1 s apart, a monitor track on `SC_IN` at −20 dB with input monitoring on, a `cap` track recording `SC_IN`. It prints one `SUMMARY` line: `reported` (input + output latency in samples, 0 when the head has no `latency` field), `trips` (5 round trips in samples) and `added` (trip − reported).

## 3. ASIO4ALL (the target)

For **each** head, in the order 1737, 1736, main:
1. Copy `C:\sc\mon-<head>-asio-target\release\soundcraft.exe` to `E:\soundcraft2026\asio-host\soundcraft.exe`.
2. `restore.ps1`, then `verify.ps1`. If verify fails, skip ASIO for that head and report.
3. Smoke check 25 (`run_smoke_win.py --system ASIO --device "ASIO4ALL" --only 25`, or your usual way of running only 25). Note PASS/FAIL.
4. Under the audio lock, three launches per buffer:
```
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
$R="E:\soundcraft2026\results\1737-monitor-latency\asio"
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"; $env:SC_IN="In 3"
foreach ($r in 1,2,3) { foreach ($b in 64,128,256,1024) {
  py $H\audio_lock.py $py $H\mon.py E:\soundcraft2026\asio-host\soundcraft.exe "$R\<head>\b$b-r$r" $b base
} }
```
4b. Reopen case (the Mac found #1737's monitor gains many buffers after an identical Apply while monitoring; main and the control do not). Copy `~/sc-results4/overnight-1130/measure/tools/mon_reapply.py` next to your `mon.py` and give it the same three WINDOWS.md §1 edits (its extra `ui.audio_device` call too). Case `reapply` does an identical Apply, waits 2 s, then records a pass:
```
foreach ($b in 64,128,256,1024) {
  py $H\audio_lock.py $py $H\mon_reapply.py E:\soundcraft2026\asio-host\soundcraft.exe "$R\<head>\b$b-reapply" $b base reapply reapply
}
```
ASIO4ALL asks for a reset about 500 ms after an Apply (#1775's finding); note from the app log whether a reset reopen followed each Apply, since that is a second reopen.
5. Check 25 again. Claim "Model 12" for that head only if check 25 passes both before and after; otherwise write "ASIO4ALL (device not verified)".

If a run records no clip or no echo, keep its folder, note it and go on (on `main`, ASIO4ALL placement failed because the input opens after the output; the monitor may fail too: that is a result).

## 4. WASAPI (the same comparison)

Look only (Cancel, no change): Sound › Recording › 麥克風 (Model 12) › Advanced › Default Format. Write the channel count into `steps.txt`.
- **Capture endpoint has 3 or more channels:** run step 3.4 with `$env:SC_SYSTEM="WASAPI"; $env:SC_DEV="Model 12"; $env:SC_IN="In 3"` on the three non-ASIO builds (`C:\sc\mon-<head>-target\release\soundcraft.exe`, no host-path copy, no check 25), into `...\wasapi\<head>\`. Shared mode ignores the buffer asked (the engine period, about 10 ms): record `buffer_running` per run.
- **Capture endpoint at 2 channels** (as left on 2026-11-29): In 3 cannot open in Shared mode (main and these heads have no Exclusive mode; that is #1963). Do not change the endpoint. Mark WASAPI "not measurable without changing the endpoint (user decision)", and instead run on all three heads `run_smoke_win.py --system WASAPI --device "Model 12" --only 6` (input opened at launch or not) to confirm #1737 behaves as main on WASAPI.

## 5. Report back

Per host and head, one row per buffer: buffer asked / running, `reported` (in + out), the 15 trips (3 launches × 5), their spread (max − min), `added` values, and check 25 before/after (ASIO). Copy the result folders back as `1737-monitor-latency-win\`. Every WARN/ERROR line of the app logs, every run without a clip.

How to read it:

| Host | #1737 holds when | Fails when |
|---|---|---|
| ASIO4ALL, after reopen (4b) | #1737's `reapply` trips equal its `base` trips | #1737's `reapply` trips exceed `base` by whole buffers (Mac: +27 to +28 buffers at 64, +2 at 1024) while the control's stay put |
| ASIO4ALL | every #1737 trip = `reported` (added 0, or a constant within ±2 samples that also appears on the control minus one buffer) and the control/main trips are one buffer longer | #1737 trips equal the control's, or vary by one buffer between launches (the order is not kept) |
| WASAPI | all heads equal (input-first is off by design) | heads differ |

Note for ASIO4ALL: its own reported latencies may not include the Model 12's USB/converter delay; a constant extra on **all** heads is the driver's under-report, not #1737. The test of #1737 is the one-buffer step between #1737 and the control.
