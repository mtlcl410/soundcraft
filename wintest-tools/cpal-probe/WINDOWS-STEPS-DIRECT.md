# cpal-probe `--host asio-direct` on Windows: the UFX without cpal's ASIO host

Follow-up to [WINDOWS-STEPS-VARIANTS.md](WINDOWS-STEPS-VARIANTS.md). Measured so far on "ASIO
Fireface USB", 48 kHz, buffer 256, with cpal 0.18.2 (b89a7c3e, 60 s runs after a verified power
cycle): open 1 53/60 pulses; open 2 every other pulse for 13 s, then only the noise floor; open 3
and later floor-only, until the next power cycle, whether cpal loads the other ASIO drivers or
not. FL Studio on the same driver: 59/59 on the first and the second open.

`--host asio-direct` drives the driver through **asio-sys 0.4.0 directly** (the same crate cpal
0.18.2 uses underneath), in the sequence a plain DAW host uses:

1. `Asio::new()` and `load_driver("ASIO Fireface USB")`: only this driver is loaded (no
   enumeration of the other installed drivers).
2. Query channels, rate, buffer size and sample types; set 48000 only if the driver is elsewhere.
3. **One** `ASIOCreateBuffers` for the input and output channels together (cpal does input-only
   create, Start, then Stop, Dispose, and a second create with both directions).
4. Zero both halves of every output channel, register **one** buffer callback, `ASIOStart` once.
5. In each buffer switch: copy `--in-ch` from this half, write the pulse (0.1 = −20 dBFS, one
   sample at each output frame multiple of 48000) into this half of every opened output, zero
   elsewhere.
6. Teardown, each step logged with its result: `ASIOStop`, `ASIODisposeBuffers`, `ASIOExit` +
   unload. Then `main` returns normally.

What asio-sys still does on its own (from its source; not reachable through its public API):
`ASIOOutputReady` once just before `ASIOCreateBuffers` (in the Initialized state, never while
Running), and, if that call succeeds, after every buffer switch. It also answers the driver's
"selector supported" queries for reset, resync, latency change, engine version and time info.
Every driver message reaches the probe and is logged (`# asio.msg` lines).

The log has the same summary lines and `[out]` / `[in]` CSV sections as the cpal mode (one
callback serves both, so both sections have one row per buffer switch), plus:

- `# asio.switches=… index_repeats=… first_indices=0101…`: the buffer index sequence the driver
  gave (`index_repeats` = the same half twice in a row).
- `# asio.cb_dur_us p50/p99/max`: time spent in the callback.
- `# asio.pulses_written=… pulse_halves=0110…`: the buffer half each pulse was written into.
- `# asio.messages=…` and `# asio.msg @t ms …`: driver messages (reset or resync requests,
  latency changes, overloads, rate changes).
- `[asio]` CSV (buffer index, callback flag, driver system time, callback duration per switch)
  and `[pulses]` CSV (pulse number, buffer half, switch number).
- `# ev` lines: every ASIO step with its `Result` and duration, including the teardown.

`analyse_probe.py` (same head) reads these and adds, per written pulse, whether it arrived
(`x` / `.`) and the missing pulses per buffer half.

Only the Int32LSB sample type is handled; the UFX reports it. Any other type stops the take before
`ASIOCreateBuffers` with `unsupported … sample type …` in the console and the log, and the
driver is still torn down.

**Turn the monitors and headphones down**: the first two outputs get one click per second.

## 0. Pre-check and build

As in [WINDOWS-STEPS.md](WINDOWS-STEPS.md) §0 and §1 (no SoundCraft, DAW or ASIO tool running;
TotalMix may stay open; UFX at 48 kHz; the same `CPAL_ASIO_DIR`). Build this head:

```powershell
cd <your soundcraft clone>
git fetch https://github.com/mtlcl410/soundcraft.git wintest/cpal-probe
git switch --detach FETCH_HEAD
git log -1 --format=%h                      # must print the SHA you were given
echo $env:CPAL_ASIO_DIR
cd wintest-tools\cpal-probe
cargo build --release --locked
$P = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory + "\release\cpal-probe.exe"
mkdir runs -Force | Out-Null
$D = "ASIO Fireface USB"
& $P --list --host asio-direct              # registry names only, loads no driver; must show "ASIO Fireface USB"
```

Cable: the UFX analog loop into **In 5** (`--in-ch 4`), as before. `--out-chans 2` opens
playback 1/2; as in the earlier stages, that must reach the output the loop cable comes from (see
`$OC` in WINDOWS-STEPS-VARIANTS.md §0). If the stage-A runs needed `$OC = 3` or `4`, use that value
instead of `2` in every command below.

Helper for a **verified power cycle** (paste once into the PowerShell window):

```powershell
function Wait-UfxPowerCycle {
    $ufx = { Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.FriendlyName -like "*Fireface*" } }
    if (-not (& $ufx)) { Write-Host "UFX not present now: switch it ON first"; return }
    Write-Host "Switch the UFX OFF now ..."
    while (& $ufx) { Start-Sleep -Seconds 1 }
    Write-Host "UFX gone ($(Get-Date -Format HH:mm:ss)). Switch it ON now ..."
    while (-not (& $ufx)) { Start-Sleep -Seconds 1 }
    Write-Host "UFX back ($(Get-Date -Format HH:mm:ss)); waiting 15 s"
    Start-Sleep -Seconds 15
    Write-Host "ready"
}
```

Analyse every run right after it ends, and **do not stop early**: run D1 to D7 and the controls
in full whatever the results, so the whole sequence is on record.

```powershell
function Analyse($name) {
    python analyse_probe.py runs\$name.log runs\$name.wav > runs\$name.txt
    Select-String -Path runs\$name.txt -Pattern "quick_check|pulses found|missing pulses|arrived per|index repeats|asio.messages|asio.msg|errors=|# error"
    Select-String -Path runs\$name.log -Pattern "# ev .*(ASIOCreateBuffers|ASIOStart|ASIOStop|ASIODisposeBuffers|ASIOExit)"
}
```

## 1. Power cycle

```powershell
Wait-UfxPowerCycle        # wait for "ready"; note the times it prints
```

Nothing may open the UFX through ASIO between "ready" and D1 (`--list --host asio-direct` is fine:
it loads no driver).

## 2. D1 to D5: asio-direct, 5 separate processes, 60 s each

```powershell
& $P --host asio-direct --out $D --in $D --in-ch 4 --in-chans 6 --out-chans 2 --secs 60 --wav runs\D1.wav --log runs\D1.log
Analyse D1
& $P --host asio-direct --out $D --in $D --in-ch 4 --in-chans 6 --out-chans 2 --secs 60 --wav runs\D2.wav --log runs\D2.log
Analyse D2
& $P --host asio-direct --out $D --in $D --in-ch 4 --in-chans 6 --out-chans 2 --secs 60 --wav runs\D3.wav --log runs\D3.log
Analyse D3
& $P --host asio-direct --out $D --in $D --in-ch 4 --in-chans 6 --out-chans 2 --secs 60 --wav runs\D4.wav --log runs\D4.log
Analyse D4
& $P --host asio-direct --out $D --in $D --in-ch 4 --in-chans 6 --out-chans 2 --secs 60 --wav runs\D5.wav --log runs\D5.log
Analyse D5
```

## 3. D6: asio-direct, in-process reopen (4 takes of 20 s in one process)

`--reopen 3`: take 0, then 3 more takes in the same process, each a full teardown (Stop, Dispose,
Exit) and a fresh load. Files: `D6`, `D6-reopen1`, `D6-reopen2`, `D6-reopen3`.

```powershell
& $P --host asio-direct --out $D --in $D --in-ch 4 --in-chans 6 --out-chans 2 --secs 20 --reopen 3 --reopen-secs 20 --wav runs\D6.wav --log runs\D6.log
Analyse D6; Analyse D6-reopen1; Analyse D6-reopen2; Analyse D6-reopen3
```

## 4. CTRL1, CTRL2: the cpal mode as the control (all 30/30 channels, 60 s)

The original cpal run (r1): cpal's ASIO host, input built first, all channels. Expected: the
output degrades as in the earlier cpal runs.

```powershell
& $P --host asio --out $D --in $D --in-ch 4 --order in-first --secs 60 --wav runs\CTRL1.wav --log runs\CTRL1.log
Analyse CTRL1
& $P --host asio --out $D --in $D --in-ch 4 --order in-first --secs 60 --wav runs\CTRL2.wav --log runs\CTRL2.log
Analyse CTRL2
```

## 5. D7: asio-direct again, after cpal

No power cycle. Does the state cpal left behind affect asio-direct?

```powershell
& $P --host asio-direct --out $D --in $D --in-ch 4 --in-chans 6 --out-chans 2 --secs 60 --wav runs\D7.wav --log runs\D7.log
Analyse D7
```

## Record (one row per take)

| run | process / take | pulses found (of ~60 / ~20) | missing | peak | floor-only? | index repeats | asio.msg lines | errors= |
|---|---|---|---|---|---|---|---|---|
| D1 | new process | | | | | | | |
| D2 | new process | | | | | | | |
| D3 | new process | | | | | | | |
| D4 | new process | | | | | | | |
| D5 | new process | | | | | | | |
| D6 | take 0 | | | | | | | |
| D6-reopen1 | same process, take 1 | | | | | | | |
| D6-reopen2 | same process, take 2 | | | | | | | |
| D6-reopen3 | same process, take 3 | | | | | | | |
| CTRL1 | new process, cpal | | | | | | n/a | |
| CTRL2 | new process, cpal | | | | | | n/a | |
| D7 | new process, after cpal | | | | | | | |

Send back every `runs\D*.txt` and `runs\CTRL*.txt`, plus the `.log` files of D1, D2, CTRL1, D7
and of the first take with missing pulses or floor-only. Send `.wav` files only if asked.

How to read it:

- D1 to D6 all near 60/60 (or 20/20) while CTRL1/CTRL2 degrade → cpal's open or close sequence
  (the double create with a Start/Stop in between, its teardown) causes the dead output; the fix
  inside SoundCraft is to drive asio-sys this way.
- D1 to D5 degrade like cpal did → not cpal's sequence; next suspect is asio-sys itself (the
  `ASIOOutputReady` handling), which needs a patched asio-sys build.
- D7 floor-only while D1 to D6 were fine → cpal leaves the driver in a state that survives the
  process; D7 fine → the state does not survive a clean asio-sys open.
- Any `asio.msg … kAsioResetRequest` or `kAsioResyncRequest` line, any `# error` line, or a
  teardown step that is not `Ok` is a finding on its own: note the run and the time.
