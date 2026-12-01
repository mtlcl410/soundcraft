"""Driver error compensation on Windows (ASIO4ALL or WASAPI, Model 12): does a compensation of N samples move
audio takes and recorded MIDI by exactly what it should, and does the measured ASIO4ALL error bring In 3 to ~0?

usage (under the audio lock, single-wrapped):
  py audio_lock.py <python> dec_win.py <exe> <out dir> <buffer> [<buffer> ...]
env: SC_SYSTEM ("ASIO" | "WASAPI"), SC_DEV (output = input device name, e.g. "ASIO4ALL v2"),
     SC_IN (capture track input, default "In 3"), DEC_TOTAL (the measured audio error, default 645),
     DEC_OUT (output share for the MIDI check, default 200), MIDI_PORT (substring of the loopMIDI port, "m14src").

Per buffer: one fresh app (own config dir), session at 48 kHz, 120 bpm, click on, no count-off/pre-roll.
  * "cap"  mono audio on SC_IN, output none, armed: the click's analog round trip (SUB OUT L -> ch 3 on the Model 12).
  * "keys" instrument, input MIDI:*:<loopMIDI port>, armed. The script sends 16 notes on a fixed 0.5 s grid (no
    capture: ASIO4ALL holds the Model 12) and polls transport.status; per note offE = recorded - E(t_send), E(t)
    being the engine position fitted over the polls. offE's absolute value has the harness reference in it; its
    CHANGE between passes is what is judged: MIDI is stored in ticks (25 samples) and the polled reference
    wanders by up to a few tens of samples from pass to pass, so the tolerance is 40 samples. (The exact,
    to-the-sample shift is shown by the unit tests and by the Mac click method.)
Passes, each at its own place on the timeline, with driver_error {input, output} set by ui.audio_device:
  A (0, 0)                     -> the uncompensated placement: cap = the driver's error (about +645 on ASIO4ALL)
  B (DEC_TOTAL, 0)             -> default split, all on input: cap ~ 0; MIDI as A
  C (DEC_TOTAL-DEC_OUT, DEC_OUT) -> cap as B; MIDI moved earlier than A by DEC_OUT
  D (0, 0)                     -> as A (0 = unchanged, and nothing left over from B/C)
Writes log.txt and result.json in <out dir>/b<buffer>/; a PASS/FAIL table at the end of log.txt.
"""
import json, os, sys, time, threading
import numpy as np
import mido
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from sclib import SC, launch, stop, Log
from take_place import read_wav

SR = 48_000; BEAT = SR // 2; SPT = SR * 60 / 120 / 960
SYSTEM = os.environ.get("SC_SYSTEM", "ASIO"); DEV = os.environ.get("SC_DEV", "ASIO4ALL v2")
INP = os.environ.get("SC_IN", "In 3")
TOTAL = int(os.environ.get("DEC_TOTAL", "645")); OUTS = int(os.environ.get("DEC_OUT", "200"))
PORT = os.environ.get("MIDI_PORT", "m14src")
exe, outroot = sys.argv[1], os.path.abspath(sys.argv[2]); bufs = [int(b) for b in sys.argv[3:]]
if os.environ.get("MIDI_VIRTUAL"):   # macOS dry run of this harness: a CoreMIDI virtual source of its own
    OUT0 = mido.open_output(PORT, virtual=True); time.sleep(1.0)
names = [PORT] if os.environ.get("MIDI_VIRTUAL") else [n for n in mido.get_output_names() if PORT in n]
if not names:
    sys.exit(f"no MIDI output port containing {PORT!r} (start loopMIDI with that port): {mido.get_output_names()}")
OUT = OUT0 if os.environ.get("MIDI_VIRTUAL") else mido.open_output(names[0])
clock = time.perf_counter

def onsets(x, th=0.05, gap=4000):
    out, last = [], -10 ** 9
    for i in np.flatnonzero(np.abs(x) > th):
        if i - last > gap:
            pk = float(np.max(np.abs(x[i:i + 600]))); j = i
            while j > 0 and abs(x[j - 1]) > 0.02 * pk and i - j < 200: j -= 1
            out.append(j)
        last = i
    return out

def session(path):
    return json.load(open(path, encoding="utf-8"))

def audio_in(s, sess, lo, hi):
    tr = next(t for t in s["tracks"] if t["name"] == "cap"); src = {v["id"]: v for v in s["sources"]}; res = []
    for pl in tr["playlists"]:
        for c in pl["clips"]:
            a = c["content"].get("Audio")
            if not a or not (lo <= c["start"] < hi): continue
            _, x = read_wav(os.path.join(os.path.dirname(sess), src[a["source"]]["path"]))
            for o in onsets(x[:, 0]):
                at = c["start"] + (o - a.get("offset", 0)); res.append(int(at - round(at / BEAT) * BEAT))
    return res

def notes_in(s, lo, hi):
    tr = next(t for t in s["tracks"] if t["name"] == "keys"); out = []
    for pl in tr["playlists"]:
        for c in pl["clips"]:
            m = c["content"].get("Midi")
            if m and lo <= c["start"] < hi:
                out += [c["start"] + n["start"] * SPT for n in m["sequence"]["notes"]]
    return sorted(out)

def one_pass(sc, log, sess, label, start, de):
    r = sc.ok("ui.audio_device", {"driver_error": {"input": de[0], "output": de[1]}})
    log(f"[{label}] driver_error {r['driver_error']}; latency {r['latency']}; device {r.get('device')}")
    sc.ok("transport.locate", {"at": start}); time.sleep(0.5)
    polls, sends, stopflag = [], [], threading.Event(); lock = threading.Lock()
    sc.ok("transport.record")
    def poller():
        while not stopflag.is_set():
            with lock:
                a = clock(); p = sc.ex("transport.status").get("position"); b = clock()
            polls.append(((a + b) / 2, p, b - a)); time.sleep(0.02)
    th = threading.Thread(target=poller, daemon=True); th.start()
    time.sleep(2.0); t0 = clock()
    for i in range(16):
        target = t0 + 0.5 * i + (i % 10) * 2.5 / SR
        while clock() < target - 0.002: time.sleep(0.001)
        while clock() < target: pass
        t = clock(); OUT.send(mido.Message("note_on", note=60, velocity=100)); sends.append(t)
        time.sleep(0.1); OUT.send(mido.Message("note_off", note=60, velocity=0))
    time.sleep(1.0); stopflag.set(); th.join(2)
    with lock: sc.ok("transport.stop")
    time.sleep(1.5); sc.ok("session.save", {}); time.sleep(0.5)
    s = session(sess); lo, hi = start, start + 60 * BEAT
    P = np.array([(t, p) for t, p, d in polls if p and p > start + 0.3 * SR and d < 0.01])
    eA, eB = np.polyfit(P[:, 0], P[:, 1], 1)
    rec = notes_in(s, lo, hi); offE = [R - (eA * t + eB) for R, t in zip(rec, sends)]
    cap = audio_in(s, sess, lo, hi)
    res = {"de": de, "latency": r["latency"], "device": r.get("device"), "sent": len(sends), "recorded": len(rec),
           "offE": [round(v) for v in offE], "offE_med": float(np.median(offE)) if offE else None,
           "cap": cap, "cap_med": float(np.median(cap)) if cap else None, "E_slope": float(eA)}
    log(f"[{label}] MIDI {len(rec)}/{len(sends)}; offE median {res['offE_med']}; {res['offE']}")
    log(f"[{label}] cap ({INP}) click - beat: median {res['cap_med']}; {cap[:20]}")
    return res

def run(buf):
    out = os.path.join(outroot, f"b{buf}"); os.makedirs(out, exist_ok=True); log = Log(os.path.join(out, "log.txt"))
    log(f"===== {SYSTEM} {DEV} buffer {buf}; DEC_TOTAL {TOTAL}, DEC_OUT {OUTS}; MIDI port {names[0]} =====")
    proc, port = launch(exe, out); sc = SC(port); res = {}
    try:
        sc.ok("session.new", {"name": "dec", "sample_rate": SR})
        r = sc.ok("ui.audio_device", {"system": SYSTEM, "output": DEV, "input": DEV, "sample_rate": SR, "buffer_size": buf})
        time.sleep(1.0); r = sc.ok("ui.audio_device", {})
        log("device:", r.get("device"), "latency:", r.get("latency"), "driver_error:", r.get("driver_error"))
        sc.ok("track.new", {"kind": "instrument", "name": "keys"})
        sc.ok("track.input", {"tracks": ["keys"], "input": f"MIDI:*:{names[0]}"})
        sc.ok("mix.record_arm", {"tracks": ["keys"], "value": True})
        sc.ok("track.new", {"format": "mono", "kind": "audio", "name": "cap"})
        sc.ok("track.input", {"tracks": ["cap"], "input": INP})
        sc.ok("track.output", {"tracks": ["cap"], "output": "none"})
        sc.ok("mix.record_arm", {"tracks": ["cap"], "value": True})
        for o in ("countoff", "pre_post_roll", "loop_record"): sc.ok(f"options.{o}", {"value": False})
        sc.ok("options.click", {"value": True})
        sess = os.path.join(out, "dec.scraft"); sc.ok("session.save_as", {"path": sess, "replace": True}); time.sleep(0.5)
        plan = [("A", (0, 0)), ("B", (TOTAL, 0)), ("C", (TOTAL - OUTS, OUTS)), ("D", (0, 0))]
        for k, (label, de) in enumerate(plan):
            try: res[label] = one_pass(sc, log, sess, label, (k + 1) * 100 * BEAT, de)
            except Exception as e: log(f"[{label}] ERROR {e!r}"); res[label] = None
    finally:
        stop(proc, sc)
    judge(log, res, buf)
    json.dump(res, open(os.path.join(out, "result.json"), "w"), indent=1, default=str)

def judge(log, res, buf):
    g = lambda l, k: (res.get(l) or {}).get(k)
    rows = []
    def row(name, ok, detail): rows.append((name, "PASS" if ok else "FAIL", detail))
    full = all(g(l, "recorded") == 16 for l in "ABCD"); row("MIDI-16", full, [g(l, "recorded") for l in "ABCD"])
    capn = all(len(g(l, "cap") or []) >= 20 for l in "ABCD"); row("CAP-CLICKS", capn, [len(g(l, "cap") or []) for l in "ABCD"])
    if all(g(l, "cap_med") is not None for l in "ABCD"):
        A, B, C, D = (g(l, "cap_med") for l in "ABCD")
        row("AUDIO-ZERO-UNCHANGED", abs(D - A) <= 2, f"A {A}, D {D}")
        row("AUDIO-SHIFT-EXACT", abs((A - B) - TOTAL) <= 2 and abs((A - C) - TOTAL) <= 2, f"A-B {A - B}, A-C {A - C} (expect {TOTAL})")
        row("AUDIO-NEAR-ZERO", abs(B) <= 48, f"B {B} (|B| <= 48 = 1 ms; info: A is the driver's error)")
    if all(g(l, "offE_med") is not None for l in "ABCD"):
        A, B, C, D = (g(l, "offE_med") for l in "ABCD")
        # offE carries the harness reference (polled engine position), which wanders by a few tens of samples
        # from pass to pass; A, B and D all have output share 0, so their median is the reference for C.
        ref = float(np.median([A, B, D]))
        row("MIDI-ZERO-UNCHANGED", max(A, B, D) - min(A, B, D) <= 40, f"A {A:.0f}, B {B:.0f}, D {D:.0f} (spread <= 40: one tick + harness)")
        row("MIDI-SHIFT-OUTPUT", abs((ref - C) - OUTS) <= 40, f"ref-C {ref - C:.0f} (expect {OUTS} +/- 40)")
    log(f"--- b{buf} table ---")
    for r in rows: log(f"{r[0]:22} {r[1]}  {r[2]}")

for b in bufs:
    try: run(b)
    except Exception as e:
        import traceback; print(f"buffer {b}: ERROR {e}\n{traceback.format_exc()}", flush=True)
