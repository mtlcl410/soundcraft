# cpal-probe on Windows: RME Fireface UFX without SoundCraft

`cpal-probe` opens one output and one input stream with **cpal 0.18.2 alone**, the same cpal
version SoundCraft uses (its Cargo.lock is copied here). No SoundCraft code is involved. It
answers one question: do cpal and the driver on their own show what SoundCraft shows on the UFX?

- ASIO "ASIO Fireface USB", 48 kHz, buffer 256 (fixed by the driver): pulse spacing 0–24 samples
  short of 48000 in 8-sample steps, missing pulses, round trip falling 100–140 samples per
  launch, sometimes all-zero input.
- WASAPI shared output on the UFX: transport at about 2.15× real time (suspected: callbacks of
  ~920 frames instead of 480).

What it does: the output callback writes a one-sample pulse at −20 dBFS on **every** output
channel at each output frame that is a multiple of 48000, zero elsewhere. The input callback
copies one channel (`--in-ch`, 0-based: In 5 = 4) into a preallocated buffer, written as a 48 kHz
float WAV. Both callbacks log frames per callback and the cpal timestamps into preallocated
arrays; the log gets a summary (`#` lines) plus `[out]` and `[in]` CSV sections.

**Turn the monitors and headphones down**: every output gets one click per second.

Follow-up stages (fewer channels, teardown variants, in-process reopen): see
[WINDOWS-STEPS-VARIANTS.md](WINDOWS-STEPS-VARIANTS.md). asio-sys driven directly, without cpal's
ASIO host (`--host asio-direct`): see [WINDOWS-STEPS-DIRECT.md](WINDOWS-STEPS-DIRECT.md).

## 0. Pre-check (PowerShell)

```powershell
# No SoundCraft may run (one ASIO driver per process; SoundCraft would hold the UFX).
Get-Process | Where-Object { $_.ProcessName -like "soundcraft*" }
# -> must print nothing. If it prints anything: Stop-Process -Name soundcraft
```

Also close any other program that uses the UFX through ASIO (DAWs, ASIO test tools). TotalMix FX
may stay open. The UFX must be set to 48 kHz.

## 1. Build

Use the same `CPAL_ASIO_DIR` (ASIO SDK folder) and LLVM/libclang setup this machine already uses
for SoundCraft's `--features asio` builds.

```powershell
cd <your soundcraft clone>
git fetch https://github.com/mtlcl410/soundcraft.git wintest/cpal-probe
git switch --detach FETCH_HEAD
echo $env:CPAL_ASIO_DIR                  # must show the SDK path used for SoundCraft asio builds;
                                         # if empty: $env:CPAL_ASIO_DIR = "<that same path>"
cd wintest-tools\cpal-probe
cargo build --release --locked
# Works whether or not CARGO_TARGET_DIR is set:
$P = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory + "\release\cpal-probe.exe"
mkdir runs -Force | Out-Null
```

The probe is its own workspace (`[workspace]` in its Cargo.toml): it never builds or touches
SoundCraft's workspace.

## 2. Check the device names

```powershell
& $P --list --host asio
& $P --list --host wasapi
```

The names below must match the list exactly (copy them from the list if they differ).

## 3. Runs (60 s each, one at a time)

Cable: the UFX analog loop into **In 5** (any output works: the pulse is on all outputs).

```powershell
# 1. ASIO, input built first (SoundCraft's order), In 5
& $P --host asio --out "ASIO Fireface USB" --in "ASIO Fireface USB" --in-ch 4 --secs 60 --order in-first  --wav runs\r1-asio-infirst.wav  --log runs\r1-asio-infirst.log

# 2. ASIO, output built first, In 5
& $P --host asio --out "ASIO Fireface USB" --in "ASIO Fireface USB" --in-ch 4 --secs 60 --order out-first --wav runs\r2-asio-outfirst.wav --log runs\r2-asio-outfirst.log

# 3. ASIO, input first again (does the round trip move between launches?)
& $P --host asio --out "ASIO Fireface USB" --in "ASIO Fireface USB" --in-ch 4 --secs 60 --order in-first  --wav runs\r3-asio-infirst.wav  --log runs\r3-asio-infirst.log

# 4. WASAPI shared on the UFX: In 5 = channel 0 of "Analog (5+6)". Look at frames per callback.
& $P --host wasapi --out "喇叭 (RME Fireface UFX)" --in "Analog (5+6) (RME Fireface UFX)" --in-ch 0 --secs 60 --order in-first --wav runs\r4-wasapi-ufx.wav --log runs\r4-wasapi-ufx.log

# 5. Control: WASAPI shared on the Model 12, output only (its shared input endpoint is 2-ch,
#    so the In 3 loop is not reachable there). Only the frames per callback matter.
& $P --host wasapi --out "喇叭 (Model 12)" --secs 60 --log runs\r5-wasapi-model12.log
```

If a run fails to open a device, copy the console output; do not retry with other settings.

## 4. Analyse (Python 3, stdlib only)

```powershell
python analyse_probe.py runs\r1-asio-infirst.log  runs\r1-asio-infirst.wav  > runs\r1.txt
python analyse_probe.py runs\r2-asio-outfirst.log runs\r2-asio-outfirst.wav > runs\r2.txt
python analyse_probe.py runs\r3-asio-infirst.log  runs\r3-asio-infirst.wav  > runs\r3.txt
python analyse_probe.py runs\r4-wasapi-ufx.log    runs\r4-wasapi-ufx.wav    > runs\r4.txt
python analyse_probe.py runs\r5-wasapi-model12.log                          > runs\r5.txt
Get-Content runs\r1.txt, runs\r2.txt, runs\r3.txt, runs\r4.txt, runs\r5.txt
```

The pulse threshold defaults to max(0.01, 0.3 × peak); pass `--thr 0.02` if the loop gain is
unusual.

Send back `runs\r1.txt` … `runs\r5.txt` (and the `.log` files if they are small enough; the
`.wav` files only if asked).

## What to read in the report

- `frames/callback: min / max / mode`: ASIO must be 256 on every callback; WASAPI shared
  normally 480 at 48 kHz. ~920 on run 4 and 480 on run 5 would put the 2.15× on the
  driver/cpal side; 480 on both clears them.
- `frames per wall s`: ~48000 is real time; ~103000 would be 2.15×.
- `callback gaps > 1.5 periods`: callbacks that arrived late (frames not delivered on time).
- `slips vs period`: 0 everywhere is clean; −8, −16, −24 reproduce SoundCraft's pattern without
  SoundCraft.
- `missing pulses`, `ALL-ZERO input`, `exact-zero runs >= 16` (on an analog loop the noise floor
  is never exactly zero, so any run is a dropout).
- `raw round trip`: compare runs 1 and 3 (same order, two launches) and run 2.
- `errors=` in the summary: the text of each cpal error callback.
