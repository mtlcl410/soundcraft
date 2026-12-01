# Windows steps: #1846 after the MIDI Keyboard window plumbing was removed (low priority)

**Priority: low.** Run this after the current ASIO/MIDI queue. Unattended. Use the control port only (`--control 0`). Don't change Windows sound settings, the Model 12 mixer, the ASIO4ALL panel or any MIDI cabling. No GitHub writes: report back only.

| | Full SHA | Fork branch | What |
|---|---|---|---|
| Head | `568e01eaed489c152d34b45c341c9dc4271c09da` | `wintest/1846-steps` (this branch: head + these steps) | #1846's new head. It removes #1846's own copy of the MIDI Keyboard window's live path; #1764 owns that path now. MIDI Thru is unchanged |
| Before | `234b973959cbe28730a33c9c37f848dde4c0841d` | `feat/midi-thru` (current PR head) | for comparison only, if something fails |

What changed: the window's Note-On/Note-Off sending, the "MIDI Keyboard window" port, its fixed velocity 100, the feed's open-window flag and its step-entry rule are gone. The window is back to step entry, as on main. Hardware MIDI Thru should behave exactly as it did at `dfb34884`/`234b9739`.

Results go to `E:\soundcraft2026\results\1846-kbdedup\`.

## 1. Build and CI (Developer PowerShell): needed before the push
```
git -C C:\soundcraft fetch fork wintest/1846-steps
git -C C:\soundcraft worktree add --detach C:\sc\k1846 fork/wintest/1846-steps
git -C C:\sc\k1846 log -2 --format=%H
cd C:\sc\k1846
$env:CARGO_TARGET_DIR="C:\sc\k1846-target"; cargo build --release -p soundcraft
$env:CARGO_TARGET_DIR="C:\sc\k1846-target"; cargo test -p soundcraft-playback --lib
$env:CARGO_TARGET_DIR="C:\sc\k1846-target"; cargo xtask ci
```
The second line of `log -2` must be `568e01eaed489c152d34b45c341c9dc4271c09da`. Use this worktree's own `CARGO_TARGET_DIR` for every command: xtask finds the workspace from where it was built, so a shared target checks another tree. Confirm in the ci output that the paths are `C:\sc\k1846\...`.

**Expect:**
- Build OK.
- `soundcraft-playback` tests all pass, including `input_the_app_feeds_in_under_a_port_name_of_its_own_thrus_with_no_device_connected`.
- `cargo xtask ci` 7/7.

**Report this part as soon as it is done.** The push waits for it. On a failure, stop and send the full output.

## 2. Thru on the Model 12 (may follow the push)
The rig as #1846 was tested on 2026-11-26/27: a scripted keyboard on a loopMIDI port, SoundCraft's track output to the Model 12 over USB, and the Model 12's DIN MIDI OUT cabled back to a MIDI input that a separate logger reads (the Model 12's own MIDI IN, or a UM-ONE if that is what is cabled now). Only look at the cabling; don't change it. If no DIN cable is connected to the Model 12's MIDI OUT, skip this part and say so.

1. loopMIDI: if it isn't running with a port named `m14src`, start it and add that port (one action in loopMIDI's own window). If loopMIDI isn't installed, skip this part and say so.
2. `py -c "import mido; print(mido.get_input_names()); print(mido.get_output_names())"`: note the loopMIDI port, the Model 12 MIDI output name, and the input the DIN cable comes back on.
3. Copy `wintest-tools\sclient.py` and `wintest-tools\thru1846.py` to one folder and run, with the names from step 2. For the output, use the label SoundCraft shows in the track's MIDI output selector (`track.midi_output`):
   ```
   py thru1846.py C:\sc\k1846-target\release\soundcraft.exe E:\soundcraft2026\results\1846-kbdedup\m12 m14src "<Model 12 MIDI output>" "<logger input>"
   ```
4. **Expect** `RESULT PASS`:
   - 1: out of record, nothing on the wire.
   - 2: record-enabled and stopped, 4 notes on and off arrive on channel 3, and thru counts 8 sent.
   - 3: while playing, both notes go through.
   - 4: disarming ends a held note once; its later release sends nothing.

## 3. Report back
- Part 1: the two SHAs, build, playback tests (passed/failed counts), `xtask ci` per gate, and the path the ci output shows.
- Part 2: `result.txt`, the `thru diagnostics` line, and any WARN/ERROR lines in `app.log`.
