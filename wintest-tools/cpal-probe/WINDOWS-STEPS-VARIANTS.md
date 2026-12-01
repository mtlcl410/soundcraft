# cpal-probe variants on Windows: why the UFX goes dead after cpal's first ASIO open

Follow-up to [WINDOWS-STEPS.md](WINDOWS-STEPS.md) (build and pre-check are the same). Measured
so far on "ASIO Fireface USB", 48 kHz, buffer 256:

- Probe open 1 after a UFX power cycle: pulses arrive, but about 13 of 50 are missing.
- Probe opens 2 and 3 (new processes, either order): perfect callbacks, but no loop signal at
  all, only the noise floor.
- FL Studio on the same driver: 59/59 pulses on the first open and after a driver
  close/reopen. The 8-sample slips show up in every host, so they come from the driver.

cpal opens all 30 inputs and 30 outputs. These stages check whether opening fewer channels, or
another teardown, keeps the second open alive.

## New options (the defaults behave as before)

| option | what it does |
|---|---|
| `--in-chans N` / `--out-chans N` | Opens only channels 0..N-1. cpal 0.18.2's ASIO host creates ASIO buffers for exactly those channels. The input channel must be inside them: In 5 = `--in-ch 4` needs `--in-chans` ≥ 5. |
| `--teardown legacy\|drop\|pause-then-drop` | `legacy` is the default and the behaviour of every earlier run: pause both streams, then drop them in creation order. `drop`: no pause, drop in reverse order. `pause-then-drop`: pause both, then drop in reverse order. Each step is logged with a timestamp. |
| `--reopen K` / `--reopen-secs S` (default 8) | After the first take, the same process drops both streams and opens them again K times (fresh enumeration, same config), like SoundCraft's Reconnect. Files: `<name>-reopen1.wav/.log`, `<name>-reopen2.wav/.log`, … |
| `--out-only` | Output pulses only (no input), for the TotalMix meters or listening. |
| `--enum all\|lazy` | `all` (default, as before): enumerating devices loads and initialises every installed ASIO driver, once per stream. `lazy`: one enumeration per take that stops at the named driver. Not part of stages A to C. |

Each take now also writes `# in.quick_check peak=… pulses=…` to the console and the log;
`FLOOR-ONLY` appears there when no pulse is found.

## What cpal does to the driver (from the cpal 0.18.2 / asio-sys 0.4.0 source)

The log's `# ev` lines carry the same notes on the ASIO host. The ASIO calls cannot be seen from
outside the process; this list comes from reading the source.

1. **Enumerating** (`find`): for every installed ASIO driver in registry order: load +
   `ASIOInit`, `ASIOGetChannels`, `ASIOGetSampleRate`, `ASIOGetBufferSize`, `ASIOGetChannelInfo`,
   `ASIOCanSampleRate` for each common rate, then `ASIOExit` before loading the next one. This
   happens once for the input and once for the output. While the first stream is open, the
   second enumeration queries the **running** Fireface driver again and stops at the first other
   driver.
2. **First stream built** (input with `in-first`): `ASIOInit`, `ASIOGetSampleRate` (plus
   `ASIOSetSampleRate` only if the driver was not at 48 kHz), `ASIOGetBufferSize`,
   `ASIOOutputReady`, `ASIOCreateBuffers(30 inputs)`, `ASIOGetLatencies`, `ASIOStart`.
3. **Second stream built**: same driver handle, then `ASIOStop`, `ASIODisposeBuffers`,
   `ASIOCreateBuffers(30 inputs + 30 outputs)`, `ASIOGetLatencies`, `ASIOStart`. So **every
   cpal duplex open creates the buffers twice, with a start and stop in between**. A DAW host
   normally creates them once, for both directions (we cannot see what FL does).
4. **`play()` / `pause()`**: no ASIO call; only a flag that makes the callback return early. The
   driver keeps running from `ASIOStart` until the last drop.
5. **Drop**: the first stream dropped only removes its callbacks. The last one runs `ASIOStop`,
   `ASIODisposeBuffers`, `ASIOExit`.

So all three `--teardown` modes make the same ASIO calls in the same order. Earlier runs already
paused before dropping (`legacy`). Stage B therefore differs from runs r1 to r3 only in which
stream's callback is removed first. It stays in the plan as a check, but it is expected to
behave like r1 to r3. `--in-chans` / `--out-chans` (stage A) change what `ASIOCreateBuffers`
receives, so stage A is the real test.

## 0. Before the stages

- Pre-check as in WINDOWS-STEPS.md §0 (no SoundCraft or DAW running; TotalMix may stay open;
  UFX at 48 kHz). **Monitors and headphones down.**
- Build the new head (WINDOWS-STEPS.md §1; `git fetch … wintest/cpal-probe` picks it up), then:

```powershell
cd <your soundcraft clone>\wintest-tools\cpal-probe
$P = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory + "\release\cpal-probe.exe"
mkdir runs -Force | Out-Null
$D = "ASIO Fireface USB"
```

- **Output channel count** (`$OC`): `--out-chans` must include the ASIO playback channel that
  reaches the output the loop cable comes from (on the Mac: Out 3 → In 5). Check in TotalMix,
  without opening ASIO: if playback AN 1/2 (Main) reaches that output (for example Main
  mirrored to Out 3), use `$OC = 2` as planned. If that output only gets its own playback
  channel (playback 3 for Out 3), use `$OC = 3`. When unsure, use `$OC = 4`: that covers both.
  A wrong `$OC` gives no pulses, which looks like the floor-only state.

```powershell
$OC = 2     # or 3 / 4, see above
```

## Running a stage

Before each stage, **power-cycle the UFX** (coordinated with you) and wait until TotalMix sees
it again. Then run opens 1, 2, 3 and 4 to 6 in order, and analyse each one right after it ends:

```powershell
python analyse_probe.py runs\<name>.log runs\<name>.wav > runs\<name>.txt
Select-String -Path runs\<name>.txt -Pattern "quick_check|pulses found|missing pulses|\[wav\]"
```

**Floor-only state** = `pulses found: 0` (and `FLOOR-ONLY` in `quick_check`) with a peak around
the noise floor (well under 0.01). An open with some pulses, even many missing, is not
floor-only. **Stop the stage at the first floor-only open** and note which one it was. The
process for opens 4 to 6 records all three takes anyway; note the first take that is floor-only.

### Stage A: only the channels needed (`--in-chans 6 --out-chans $OC`)

```powershell
# open 1 (first open after the power cycle), 10 s
& $P --host asio --out $D --in $D --in-ch 4 --in-chans 6 --out-chans $OC --order in-first --secs 10 --wav runs\A1.wav --log runs\A1.log
# open 2, new process
& $P --host asio --out $D --in $D --in-ch 4 --in-chans 6 --out-chans $OC --order in-first --secs 10 --wav runs\A2.wav --log runs\A2.log
# open 3, new process
& $P --host asio --out $D --in $D --in-ch 4 --in-chans 6 --out-chans $OC --order in-first --secs 10 --wav runs\A3.wav --log runs\A3.log
# opens 4, 5, 6: one process, then 2 in-process reopens of 8 s (A4.wav, A4-reopen1.wav, A4-reopen2.wav)
& $P --host asio --out $D --in $D --in-ch 4 --in-chans 6 --out-chans $OC --order in-first --secs 10 --reopen 2 --reopen-secs 8 --wav runs\A4.wav --log runs\A4.log
```

Analyse `A1`, `A2`, `A3`, `A4`, `A4-reopen1`, `A4-reopen2`.

### Stage B: all 30/30 channels, `--teardown pause-then-drop`

Power-cycle the UFX first.

```powershell
& $P --host asio --out $D --in $D --in-ch 4 --teardown pause-then-drop --order in-first --secs 10 --wav runs\B1.wav --log runs\B1.log
& $P --host asio --out $D --in $D --in-ch 4 --teardown pause-then-drop --order in-first --secs 10 --wav runs\B2.wav --log runs\B2.log
& $P --host asio --out $D --in $D --in-ch 4 --teardown pause-then-drop --order in-first --secs 10 --wav runs\B3.wav --log runs\B3.log
& $P --host asio --out $D --in $D --in-ch 4 --teardown pause-then-drop --order in-first --secs 10 --reopen 2 --reopen-secs 8 --wav runs\B4.wav --log runs\B4.log
```

### Stage C (only if A **and** B both reach the floor-only state): both changes

Power-cycle the UFX first.

```powershell
& $P --host asio --out $D --in $D --in-ch 4 --in-chans 6 --out-chans $OC --teardown pause-then-drop --order in-first --secs 10 --wav runs\C1.wav --log runs\C1.log
& $P --host asio --out $D --in $D --in-ch 4 --in-chans 6 --out-chans $OC --teardown pause-then-drop --order in-first --secs 10 --wav runs\C2.wav --log runs\C2.log
& $P --host asio --out $D --in $D --in-ch 4 --in-chans 6 --out-chans $OC --teardown pause-then-drop --order in-first --secs 10 --wav runs\C3.wav --log runs\C3.log
& $P --host asio --out $D --in $D --in-ch 4 --in-chans 6 --out-chans $OC --teardown pause-then-drop --order in-first --secs 10 --reopen 2 --reopen-secs 8 --wav runs\C4.wav --log runs\C4.log
```

### Output-only check (optional, not a stage)

Opening ASIO counts as an open, so run this only **after** a stage has ended, never between a
power cycle and that stage's open 1. It plays one click per second on the first `$OC` playback
channels; watch the TotalMix playback and output meters, or listen at low volume.

```powershell
& $P --host asio --out $D --out-only --out-chans $OC --secs 20 --log runs\out-only.log
```

## Record (one row per open)

| stage | open | file | process / take | pulses found | missing | peak | floor-only? | errors= |
|---|---|---|---|---|---|---|---|---|
| A | 1 | A1 | new process | | | | | |
| A | 2 | A2 | new process | | | | | |
| A | 3 | A3 | new process | | | | | |
| A | 4 | A4 | new process, take 0 | | | | | |
| A | 5 | A4-reopen1 | same process, take 1 | | | | | |
| A | 6 | A4-reopen2 | same process, take 2 | | | | | |

Send back every `runs\*.txt`, plus the `.log` files of the first floor-only open and of the open
just before it. The `# ev` lines in those logs give the timed step sequence. Send `.wav` files
only if asked.
