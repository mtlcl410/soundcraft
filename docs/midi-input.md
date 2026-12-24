# MIDI input: playing and recording a keyboard

SoundCraft plays MIDI keyboards and pads through its instruments and records what is played into
MIDI clips.

**Where it works.** Linux (ALSA sequencer), macOS (CoreMIDI) and Windows (WinMM). It has been
played and recorded on Linux only; on macOS and Windows the code builds but has not been tried
with a device yet. There is no MIDI input on FreeBSD or in the web version. MIDI output, MIDI
clock and loop or merge recording are not there yet (see [gaps.md](gaps.md), G-02).

## 1. Switch a device on

Plug the device in. SoundCraft opens every MIDI input it finds, and looks for new ones every two
seconds, so there is usually nothing to do.

To see the devices, or to switch one off, open **Setup › Playback Engine…** and go to the
**MIDI inputs** section at the bottom. **Setup › MIDI › MIDI Input Devices…** opens the same
window.

- Each device has a checkbox with its name. Untick it and SoundCraft stops listening to that device.
- Next to it is the state: *connected*, *off*, or *could not be opened*.
- **Test** shows the last message that arrived from the device, to check that a keyboard gets
  through. Press a key and it reads, for example, *note C3 on, velocity 100, channel 1*.

On Windows many MIDI drivers let only one program use a device at a time. While SoundCraft has
a device open, another program may not be able to use it: untick the device here to give it up.

The switches are app preferences: they are kept on this computer, for every session, and a
device that was switched off stays off the next time it is plugged in. They are not part of the
session file.

## 2. Choose what a track listens to

A MIDI or instrument track listens to **all devices on all channels** until told otherwise; its
input selector reads *All MIDI*.

Click the track's input selector (in the Mix window, or the I/O column of the Edit window) to
choose one device, one channel (1–16), or both. A device the track listens to stays in the list
while it is unplugged, marked *not connected*.

Scripts and agents set the same thing with the `track.input` command. The input is written
`MIDI:<channel>:<device>`, with `*` for all:

| Input | The track listens to |
|---|---|
| `none` or `MIDI:*:*` | every device, every channel |
| `MIDI:10:*` | channel 10 of every device |
| `MIDI:*:Launchkey MK3 MIDI 1` | every channel of that device |
| `MIDI:1:Launchkey MK3 MIDI 1` | channel 1 of that device |

```json
{"command": "track.input", "params": {"tracks": [3], "input": "MIDI:10:Drum Pad"}}
```

The device name is the one shown in Setup › Playback Engine. A channel outside 1–16 means every
channel.

## 3. Play

Record-enable the track (its **R** button) or switch its input monitor on. The keyboard now plays
the track's instrument, with the transport stopped or running.

- Notes, the sustain pedal, the other controllers, pitch bend, aftertouch and program changes
  reach the instrument.
- Several devices or channels can play one track. A note held on two of them sounds until both
  let go, and each has its own sustain pedal.
- Taking the track out of record, or switching its monitor off, ends the notes that are held.

Without a keyboard, **Window › MIDI Keyboard** plays the same way: click and hold a key (left
button), or slide across the keys. From the computer keyboard, Tab to the keys, move between them
with the Left and Right arrows (Home and End for the ends), and hold Space or Enter to play the
focused key; each key is named after its note (middle C, note 60, is C3). Without the GUI,
`midi.keyboard_send` plays the open window: `{"note": 60}` sends a note on (at the window's
velocity, 100 until C/V below change it, or `"velocity"` 1 to 127) and `{"note": 60, "on": false}` its note off. While it is open it counts as a MIDI input, listed as *MIDI Keyboard* (its id is
`soundcraft:midi-keyboard`, which no device takes), so the instrument is heard and a record pass
takes what it plays even when no device is connected.
Closing the window ends the notes it holds. A device whose own port is called *MIDI Keyboard*
stays a separate input; the track input menu then lists the window as *MIDI Keyboard window*.

The window also plays from the computer keyboard while its **Computer Keyboard** switch is on (it
is on when the window opens; **Shift+K** opens and closes the window) and one of its keys has the
keyboard focus, as Pro Tools' window takes the keys while it has the focus. Click a key (or Tab to
the keys) to give it the focus; switching the switch on gives it too. A click elsewhere, Tab or
Escape takes it away, and the letters run their shortcuts again. Opening the window does not take
the focus, so a window open beside the others leaves the shortcuts alone; until a key has the
focus the window says "Click a key to play from the computer keyboard". The switch is lit while it
is on; while it is off the window says "Computer Keyboard off: keys go to shortcuts" and the
letters are not drawn on the keys.

- **A W S E D F T G Y H U J K** play one octave, from its C (A) to the next C (K): A is C, T is
  F#/Gb. The letters are shown on the keys they play.
- **Z** and **X** move that octave down and up, from C-2 to C8 (C3, middle C, when the window
  first opens). **C** and **V** lower and raise the velocity, 1 to 127, in steps of 10. The window
  shows the octave and velocity.
- The window draws four octaves, starting an octave below the one the letters play (C2 to B5 at
  first), and moves them with Z and X, so the lettered keys are always in view. At the top it shows
  C6 to G8, the highest MIDI note: at C8 the keys above G8 (H, U, J, K) play nothing.
- A note sounds while its key is held and ends when it comes up. A pitch also held by a click on
  the window's keys sounds until both let go. Keys are read by their position, so the layout is the
  same on any keyboard.
- While a key has the focus, no shortcut runs, as for any focused control: these keys play
  instead of their single-key shortcuts (T's Zoom In, and the Commands Keyboard Focus keys among
  them, such as Z for Undo). The octave and velocity line is a live region, so a screen reader
  announces Z/X and C/V changes.
- Held notes end when the switch goes off, the window closes, the keys lose the focus (a click
  elsewhere, Tab, Escape, a dialog), or SoundCraft loses focus.
- While the transport is stopped a key also step-enters its note into the selected MIDI clip at
  the insertion point, as a click does. Keys held together go in as a chord, and the insertion
  point moves on when the last one comes up. During playback or a record pass a key only plays
  along: it neither edits the clip nor moves the playhead.

## 4. Record

Record-enable one or more MIDI or instrument tracks and record as usual (**Record**, then
**Play**). No audio input is needed for a pass that records MIDI only.

When the pass stops, each track that was record-enabled and active when it started gets a MIDI
clip with what its input received: notes with their velocities, controllers, pitch bend, aftertouch and
program changes. What a pass records is settled when it starts: a track put in record while it
runs is recorded from the next pass, and one taken out of record keeps what it recorded. A track
that received nothing gets no clip. The clip covers the pass, the punch range, or the loop. A key
pressed before a punch range (during the pre-roll) and still held when it starts is recorded
from the start of the range.
One **Undo** removes the take.

Each event goes where the player heard the music when it arrived. The audio engine renders ahead of
what comes out of the speakers by the output latency the audio driver reports with each buffer (the
buffer plus the device's own output delay), and that is taken off, so a take played in time with
the click lands on the beat at any buffer size. A key played before the first sound of a pass from
stop goes to the start of the pass; in loop recording, a key heard just before the loop went round
belongs to that round. Without a reported output latency, the position the engine was rendering is
used. That includes WASAPI on Windows: the figure it gives (through cpal) counts the stream latency
twice and was not the same from one launch to the next, so it is not taken, and MIDI recorded over
WASAPI stays where it was rendered, as before. What the instrument plays live is not delayed by
this. An audio callback that runs late takes what arrived meanwhile as that much older, so it can
place it up to its lateness early, but never before what was played ahead of it: the take keeps the
order things were played in.

**Setup › MIDI › MIDI Input Filter…** keeps kinds of messages (for example aftertouch) out of
recordings.

## If something is lost

The path from a device to the engine has a fixed size. If a device sends more than it holds
(thousands of messages in a few milliseconds), SoundCraft drops the excess and then ends every
note that device is holding, so nothing is left sounding. Press the keys again to go on. The
same happens when a device is unplugged with keys down.

If that happens during a record pass, the status line says the take is incomplete, and the notes
that were held end at that point in the clip. The status line also says so when the audio engine
did not answer at the end of the pass (an audio device that stopped): the last notes played may
then be missing, and a new pass that records MIDI does not start until the audio engine answers. The MIDI inputs section of Setup › Playback Engine
shows how many messages were dropped.

## For agents

`ui.inspect` reports `midi_inputs` (name, enabled, open), `midi_events` (messages received so far)
and `midi_events_dropped`. See [control-protocol.md](control-protocol.md).
