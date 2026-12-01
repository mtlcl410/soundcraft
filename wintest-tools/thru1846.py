"""#1846 MIDI Thru on Windows, unattended: scripted keyboard (loopMIDI port) -> SoundCraft ->
Model 12 USB MIDI out -> DIN -> a MIDI input the logger reads (the Model 12's own MIDI IN through
its DIN loop, or a UM-ONE, whichever is cabled; pass its name as mido lists it).

usage: py thru1846.py <soundcraft.exe> <outdir> <keyboard port> <output port> <logger port>
  keyboard port: the loopMIDI port (e.g. the one containing "m14src")
  output port:   the Model 12's MIDI output as SoundCraft lists it (track.midi_output label)
  logger port:   the input the DIN cable comes back on, as mido.get_input_names() lists it
"""
import json, os, sys, time
import mido
from sclient import SC, launch

exe, out, kb_name, out_port, log_port = sys.argv[1:6]
os.makedirs(out, exist_ok=True)
res = open(os.path.join(out, "result.txt"), "w")
fails = []


def say(*x):
    s = " ".join(str(v) for v in x)
    print(s, flush=True)
    res.write(s + "\n")
    res.flush()


def check(name, ok, detail=""):
    say(("PASS " if ok else "FAIL ") + name, detail)
    if not ok:
        fails.append(name)


kb_raw = next(n for n in mido.get_output_names() if kb_name in n)
got = []
logger = mido.open_input(next(n for n in mido.get_input_names() if log_port in n), callback=lambda m: got.append((time.perf_counter(), m)))
kb = mido.open_output(kb_raw)
proc, port = launch(exe, os.path.join(out, "cfg"), os.path.join(out, "app.log"))
sc = SC(port)


def thru():
    return ((sc.call("ui.inspect", {}).get("result") or {}).get("midi_output_status") or {}).get("thru") or {}


def notes_on_wire(t0, channel):
    return [(m.type, m.note) for t, m in got if t >= t0 and m.type in ("note_on", "note_off") and m.channel == channel]


def strike(notes):
    for n in notes:
        kb.send(mido.Message("note_on", note=n, velocity=100))
        time.sleep(0.15)
        kb.send(mido.Message("note_off", note=n, velocity=0))
        time.sleep(0.15)


try:
    sc.ex("session.new", {"name": "thru1846", "sample_rate": 48000})
    sc.ex("track.new", {"kind": "midi", "name": "Ext"})
    # Input: only the scripted keyboard, so the DIN loop back into the Model 12 is never an input.
    sc.ex("track.input", {"tracks": ["Ext"], "input": f"MIDI:*:{kb_name}"})
    say("route:", sc.ex("track.midi_output", {"tracks": ["Ext"], "output": f"MIDI:3:{out_port}"}))
    time.sleep(3)
    st = (sc.call("ui.inspect", {}).get("result") or {}).get("midi_output_status") or {}
    say("output status:", json.dumps({k: st.get(k) for k in ("error", "ports")})[:500])

    # 1. Not record-enabled: nothing on the wire.
    t0 = time.perf_counter()
    strike([60, 62])
    time.sleep(0.5)
    check("1 out of record: nothing on the wire", notes_on_wire(t0, 2) == [], str(notes_on_wire(t0, 2)))

    # 2. Record-enabled, stopped: each note on and off, re-channelled to channel 3.
    sc.ex("mix.record_arm", {"tracks": ["Ext"], "value": True})
    time.sleep(0.5)
    t0, s0 = time.perf_counter(), thru().get("sent", 0)
    strike([60, 64, 67, 72])
    time.sleep(0.5)
    wire = notes_on_wire(t0, 2)
    check("2 armed: 4 notes on and off on channel 3", wire == [(k, n) for n in (60, 64, 67, 72) for k in ("note_on", "note_off")], str(wire))
    check("2 thru sent 8", thru().get("sent", 0) - s0 == 8, str(thru().get("sent", 0) - s0))

    # 3. Playing: thru carries on.
    sc.ex("transport.play", {})
    time.sleep(0.5)
    t0 = time.perf_counter()
    strike([65, 69])
    time.sleep(0.5)
    sc.ex("transport.stop", {})
    check("3 while playing: 2 notes on and off", len([w for w in notes_on_wire(t0, 2) if w[1] in (65, 69)]) == 4, str(notes_on_wire(t0, 2)))

    # 4. A held note ends on disarm; its later release sends nothing more.
    t0 = time.perf_counter()
    kb.send(mido.Message("note_on", note=55, velocity=100))
    time.sleep(0.5)
    sc.ex("mix.record_arm", {"tracks": ["Ext"], "value": False})
    time.sleep(0.5)
    kb.send(mido.Message("note_off", note=55, velocity=0))
    time.sleep(0.5)
    check("4 disarm ends the held note once", notes_on_wire(t0, 2) == [("note_on", 55), ("note_off", 55)], str(notes_on_wire(t0, 2)))

    t = thru()
    say("thru diagnostics:", json.dumps(t))
    say("midi_events_dropped:", (sc.call("ui.inspect", {}).get("result") or {}).get("midi_events_dropped"))
    say("RESULT", "PASS" if not fails else "FAIL " + ", ".join(fails))
finally:
    proc.terminate()
    kb.close()
    logger.close()
