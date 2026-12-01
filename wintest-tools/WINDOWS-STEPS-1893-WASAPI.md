# Windows steps, round 2: #1893 on WASAPI after the report fix

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Fix (new) | `095534143672a73dc5ff866496bb6e05ed4497f2` | `wintest/1893-midi-latency` | `0c537248` + "do not take WASAPI's output report as the output latency". The PR head |
| Fix (old) | `0c537248a2715b8dc5f6411f193adc2786ad778f` | — | the head measured on 12-01 (−1964…−2367 on WASAPI) |
| ASIO test head (new) | `5f378f7175891d22f0b22a3397d6d86660760f1b` | `wintest/asio-1893` | the old ASIO test head `c1265b95` + the new commit. **Test only** |
| ASIO test head (old) | `c1265b95bc5239ffa303a0d4cadf7839f5b2d123` | — | its non-ASIO build shows cpal's raw WASAPI report in `latency.output` (it has #1735) |
| main | `bb486228cd02001644ba239c65a0194cd7573851` | `origin/main` | the WASAPI "before" |
| Steps | the tip of `wintest/1893-steps` | `wintest/1893-steps` | the new fix + `wintest-tools/` only |

Print each worktree's `git log -1 --format=%H` and check it against the table.

**Unattended, test only.** Use the control port only (`--control 0`). Don't change Windows sound settings, the endpoint format, the Model 12 mixer or the ASIO4ALL panel. No GitHub writes: report back only. Results go to `E:\soundcraft2026\results\1893-midi-latency\r2\`.

## What changed and what to look for
- On 12-01 the old fix head placed MIDI on WASAPI 2250–2650 samples earlier than main, a different amount each launch (main: +244…+307, the old fix: −1964…−2367).
- That amount is cpal's WASAPI "playback − callback" time. It is the frames written less the IAudioClock device position, plus GetStreamLatency. The device position is already the sample playing at the speakers, so the stream latency is counted twice.
- The new commit drops WASAPI's report. Recorded MIDI on WASAPI is then placed exactly as on main, and `latency.output` reads null on WASAPI.
- On Core Audio and ASIO nothing changes.

## 1. Build (Developer PowerShell)
```
git -C C:\soundcraft fetch fork wintest/1893-midi-latency wintest/asio-1893 wintest/1893-steps
git -C C:\soundcraft worktree add --detach C:\sc\m1893-fix2  fork/wintest/1893-midi-latency
git -C C:\soundcraft worktree add --detach C:\sc\m1893-asio2 fork/wintest/asio-1893
git -C C:\soundcraft worktree add --detach C:\sc\m1893-steps2 fork/wintest/1893-steps
foreach ($h in "fix2","asio2","steps2") { git -C C:\sc\m1893-$h log -1 --format=%H }
git -C C:\sc\m1893-steps2 diff --stat fork/wintest/1893-midi-latency HEAD   # expect only wintest-tools/ files
cd C:\sc\m1893-fix2
$env:CARGO_TARGET_DIR="C:\sc\m1893-fix2-target"; cargo build --release -p soundcraft
$env:CARGO_TARGET_DIR="C:\sc\m1893-fix2-target"; cargo test -p soundcraft-playback --lib
cd C:\sc\m1893-asio2
$env:CARGO_TARGET_DIR="C:\sc\m1893-asio2-target";      cargo build --release -p soundcraft
$env:CARGO_TARGET_DIR="C:\sc\m1893-asio2-asio-target"; cargo build --release -p soundcraft --features asio
$env:CARGO_TARGET_DIR="C:\sc\m1893-asio2-asio-target"; cargo test -p soundcraft-playback --lib --features asio
```
Use new target folders: the earlier ones (`m1893-fix-target`, `m1893-asio-target`, ...) hold the old heads and are still needed in step 3. Never point two heads at one target folder: cargo goes by mtime and can keep a stale build.

**Expect:**
- All `soundcraft-playback` tests pass at both heads, including the two new ones: `a_wasapi_output_report_is_not_taken_as_the_output_latency` and `on_wasapi_recorded_midi_stays_where_it_was_rendered`.
- Record the SHA256 of each `soundcraft.exe`.

The binaries of 12-01 are reused as they are: `C:\sc\m1893-main-target\release\soundcraft.exe` (main), `C:\sc\m1893-fix-target\release\soundcraft.exe` (old fix), `C:\sc\m1893-asio-target\release\soundcraft.exe` (old ASIO test head, non-ASIO build). Check their SHA256 against the 12-01 log. If one is gone, rebuild it from its SHA in its own worktree and target folder.

## 2. Harness
- Use **the same harness as the 12-01 W1/W3 runs**: `m14win.py` in `grid` mode, or `dec_win2.py` where W1 used it.
- MIDI goes through the rig's teVirtualMIDI port **`KB`**, exactly as those scripts already do. mido isn't installed: don't install it, and don't switch to loopMIDI. The `keys` track's input is the `KB` port as `setup.midi_input_devices` lists it.
- **E(t) poll filter:** in the fit of the engine position E(t), keep only the `transport.status` polls whose round trip `d < 0.05` s (the Windows rig's filter, as on 12-01).
- The result per pass is `offE` = recorded − E(t_send), in samples: the median of pass C and of pass F, plus 24/24 and 12/12 counts.
- Also record, per launch, `ui.audio_device`'s `device.buffer_size`, plus `latency.output` and `latency.input` when the key exists. On main and both fix heads there is no `latency` key, so record "no key", not null. Ask twice, 1 s apart: the first answer can come before the first callback.

## 3. WASAPI W1 again (Model 12, WASAPI, about 40 min)
```
$env:SC_SYSTEM="WASAPI"; $env:SC_DEV="Model 12"
$H="$env:USERPROFILE\sc-smoke\helpers"; $py="$env:USERPROFILE\sc-venv\Scripts\python.exe"
```
Alternate the heads, one fresh launch per buffer, buffers `64 256 1024` per launch round:

| Round | Head | exe |
|---|---|---|
| 1 | main | `C:\sc\m1893-main-target\release\soundcraft.exe` |
| 2 | fix2 | `C:\sc\m1893-fix2-target\release\soundcraft.exe` |
| 3 | main | as round 1 |
| 4 | fix2 | as round 2 |
| 5 | old fix | `C:\sc\m1893-fix-target\release\soundcraft.exe` (reference: should repeat 12-01) |

Run each round under the audio lock with the 12-01 command line (`py $H\audio_lock.py $py <script> <exe> grid 64 256 1024`). Wrap the lock only once.

**Latency polling (W2), in the same session:** after round 5, launch each of these once per buffer 64 / 256 / 1024, with a fresh config. Send `session.new` at 48 kHz, then `ui.audio_device {"system":"WASAPI","output":"Model 12…","input":"Model 12…","sample_rate":48000,"buffer_size":N}`. Start the transport (Play, no record) and poll `ui.audio_device` every 1 s for 20 s:
- `C:\sc\m1893-asio-target\release\soundcraft.exe` (old ASIO test head, non-ASIO build). It shows **cpal's raw WASAPI report**. Record all 20 `latency.output.samples` values per buffer.
- `C:\sc\m1893-asio2-target\release\soundcraft.exe` (new ASIO test head, non-ASIO build). Record `latency.output`.

Then repeat the old-head poll once more with a fresh launch at 256, to see whether the raw report moves between launches.

**Expect:**
- **fix2 − main** in the median `offE` (C and F) is within **±25 samples** (one tick) at every buffer, in both pairs (1–2, 3–4). fix2 is as stable across rounds as main (main was +244…+307 on 12-01).
- Old fix (round 5): −1964…−2367 again, or similar. Its difference from main should match the old ASIO head's raw `latency.output.samples` at that buffer, within about 25 samples plus the launch-to-launch spread you see in the poll.
- The old ASIO head's raw report is around 2250–2650 samples. It is the same within one launch but differs between launches and buffers. Record the min/max per launch.
- The new ASIO head's `latency.output` is **null** at every poll, while `latency.input` still shows a number.

FAIL if fix2 − main is outside ±25 at any running buffer, or if `latency.output` on the new ASIO head is ever non-null on WASAPI.

## 4. ASIO4ALL grid: no change (about 15 min)
1. Close every SoundCraft. Copy `C:\sc\m1893-asio2-asio-target\release\soundcraft.exe` to `E:\soundcraft2026\asio-host\soundcraft.exe`.
2. Run `restore.ps1`, then `verify.ps1`. If verify fails, skip ASIO and report.
3. Smoke check 25. Note PASS/FAIL.
4. Run under the audio lock, grid mode, once, with the 12-01 command line:
```
$env:SC_SYSTEM="ASIO"; $env:SC_DEV="ASIO4ALL v2"
py $H\audio_lock.py $py <script> E:\soundcraft2026\asio-host\soundcraft.exe grid 64 256 1024
```
5. Run check 25 again, then `restore.ps1` + `verify.ps1`.

**Expect:**
- `latency.output` is the same as 12-01 on the old ASIO head (140 / 332 / 1100 at 64 / 256 / 1024, or whatever buffer ASIO4ALL actually runs).
- The median `offE` per buffer is within ±25 samples of the 12-01 `wintest/asio-1893` (`c1265b95`) run.
- `c = offE + B_cb/2 + shift` is again about 526–550.
- Claim "Model 12" only if check 25 passes before and after.

## 5. Report back
- SHAs and exe SHA256s, plus the test results of step 1.
- A table per round, head and buffer (asked / running): the `offE` medians for C and F, 24/24 and 12/12, and `latency` (or "no key").
- fix2 − main per buffer and pair.
- The W2 poll: per launch, the min/median/max of the old head's raw `latency.output.samples`, and the new head's values (null expected).
- ASIO: per buffer, `latency.output`, the `offE` medians, `c`, and check 25 before and after.
- Every WARN/ERROR line of the app logs, plus the last 50 lines on any crash or missing note.
- The result folder, copied back as `1893-midi-latency-win-r2\`.
