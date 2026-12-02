"""Software monitor round trip, at launch and after an identical Apply while monitoring (TEST ONLY).
Same method as the overnight Mac run (~/sc-results4/overnight-1130/measure/tools/mon_reapply.py, a copy of
g01-auto/recording/tools/mon.py): 5 pulses at -20 dBFS on Main, 1 s apart; a "monitor" track on SC_MON_IN
at -20 dB with input monitoring on; a "cap" track records SC_IN; each round trip = first echo after a
pulse in the take. Case "reapply" sends an identical ui.audio_device, waits SC_REAPPLY_WAIT s (default 2;
on ASIO4ALL the driver's reset and SoundCraft's own reopen follow the Apply), then records a pass.
This port only replaces the Mac helper imports with sclib/take_place from this folder, reads the device
from the environment, and logs the device, the buffer it runs at, and the reset/reopen log lines.

usage: python mon_reapply.py <exe> <outdir> <buffer> <case> ...   case = base | reapply
env:   SC_SYSTEM (ASIO), SC_DEV ("ASIO4ALL v2"), SC_IN ("In 3"), SC_MON_IN (= SC_IN)"""
import json, os, sys, time, wave
import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import sclib  # noqa: E402
from take_place import read_wav  # noqa: E402

SR = 48_000
SYSTEM = os.environ.get("SC_SYSTEM", "ASIO")
DEV = os.environ.get("SC_DEV", "ASIO4ALL v2")
INP = os.environ.get("SC_IN", "In 3")
MON_IN = os.environ.get("SC_MON_IN", INP)
WAIT = float(os.environ.get("SC_REAPPLY_WAIT", "2"))
AMP = 0.1
EVENTS = ("audio devices opened", "audio device reset", "input stream error", "audio stream error", "is not available")

args = [a for a in sys.argv[1:] if not a.startswith("--")]
exe, out, buf = args[0], os.path.abspath(args[1]), int(args[2])
cases = args[3:]
os.makedirs(out, exist_ok=True)
say = sclib.Log(os.path.join(out, "result.txt"))
proc, port = sclib.launch(exe, out)
sc = sclib.SC(port)
cfg = {"system": SYSTEM, "output": DEV, "input": DEV, "sample_rate": SR, "buffer_size": buf}


def log_lines():
    p = os.path.join(out, "app.log")
    return open(p, encoding="utf-8", errors="replace").read().splitlines() if os.path.exists(p) else []


try:
    sc.ex("ui.audio_device", cfg)
    time.sleep(2)  # the driver's reset after the open, and SoundCraft's reopen, settle first
    x = np.zeros(7 * SR)
    x[SR:6 * SR:SR] = AMP
    src = os.path.join(out, "pulses.wav")
    with wave.open(src, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR); w.writeframes((x * 32767).astype("<i2").tobytes())
    sc.ex("file.import_audio", {"path": src, "new_tracks": True, "at": 0})
    sc.ex("track.new", {"format": "mono", "kind": "audio", "name": "monitor"})
    sc.ex("track.input", {"tracks": ["monitor"], "input": MON_IN})
    sc.ex("mix.volume", {"tracks": ["monitor"], "db": -20})
    sc.ex("mix.input_monitor", {"tracks": ["monitor"], "value": True})
    sc.ex("track.new", {"format": "mono", "kind": "audio", "name": "cap"})
    sc.ex("track.input", {"tracks": ["cap"], "input": INP})
    sc.ex("track.output", {"tracks": ["cap"], "output": "none"})
    sc.ex("mix.record_arm", {"tracks": ["cap"], "value": True})
    sess = os.path.join(out, "monitor.scraft")
    sc.ex("session.save_as", {"path": sess})
    time.sleep(1.5)
    d = sc.ex("ui.audio_device", {})
    lat = d.get("latency") or {}
    rep = sum((lat.get(k) or {}).get("samples", 0) for k in ("input", "output"))
    say("device", json.dumps(d.get("device")), "latency", json.dumps(lat), "reported rt", rep)
    rows = []
    seen = len(log_lines())
    for case in cases:
        if case == "reapply":
            r = sc.ex("ui.audio_device", cfg)
            time.sleep(WAIT)
            say("reapply", json.dumps((r or {}).get("device")), "latency now", json.dumps(sc.ex("ui.audio_device", {}).get("latency")))
        lines = log_lines()
        for l in lines[seen:]:
            if any(e in l for e in EVENTS):
                say("   log:", l[-220:])
        seen = len(lines)
        s0 = json.load(open(sess, encoding="utf-8"))
        before = {v["id"] for v in s0["sources"]}
        sc.ex("transport.rtz"); sc.ex("transport.record"); time.sleep(7.5); sc.ex("transport.stop"); time.sleep(2.5)
        sc.ex("session.save", {})
        s = json.load(open(sess, encoding="utf-8"))
        srcs = {v["id"]: v for v in s["sources"]}
        tr = next(t for t in s["tracks"] if t["name"] == "cap")
        clips = [c for pl in tr["playlists"] for c in pl["clips"] if c["content"].get("Audio") and c["content"]["Audio"]["source"] not in before]
        if not clips:
            say(case, "no clip"); continue
        a = clips[0]["content"]["Audio"]
        _, au = read_wav(os.path.join(os.path.dirname(sess), srcs[a["source"]]["path"]))
        y = np.abs(au[:, 0])
        peaks = np.flatnonzero(y > AMP * 0.5)
        firsts = [p for i, p in enumerate(peaks) if i == 0 or p - peaks[i - 1] > SR // 2]
        trips = []
        for p in firsts:
            win = y[p + 16:p + SR // 2]
            e = np.flatnonzero(win > AMP * 0.025)
            if len(e):
                trips.append(int(e[0]) + 16)
        row = {"case": case, "trips": trips, "added": [t - rep for t in trips], "peak_dbfs": round(20 * np.log10(max(y.max(), 1e-9)), 1)}
        say(json.dumps(row)); rows.append(row)
    w = [l.strip()[:220] for l in log_lines() if " WARN " in l or " ERROR " in l]
    say("WARN/ERROR", len(w)); [say("  ", l) for l in w[:10]]
    say("SUMMARY", json.dumps({"buf": buf, "reported": rep, "rows": rows}))
finally:
    sclib.stop(proc, sc)
