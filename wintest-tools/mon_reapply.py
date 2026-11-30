"""(Copy of g01-auto/recording/tools/mon.py: case "reapply" does an identical Apply, then waits 2 s, before that pass.)
Software monitor round trip on the UFX loopback at low level (source pulses -20 dBFS, monitor
track -20 dB so each echo is 20 dB down). Based on ~/sc-handoff/tools/monitor_latency.py.
usage: mon.py <exe> <outdir> <buffer> [--latent] <case> ...   case = off | on (Low Latency Monitoring)
--latent: a third, silent track carries a Maximizer (delay compensation has something to compensate)."""
import json, os, sys, time, wave
import numpy as np
sys.path.insert(0, os.path.expanduser("~/sc-results4/hw-loop")); sys.path.insert(0, os.path.expanduser("~/sc-results4/g01-auto/recording/tools"))
from hwlib import SC, SR, DEV, Log, launch, read_wav, stop_app  # noqa
DEV = os.environ.get("SC_DEV", DEV); INP = os.environ.get("SC_IN", "In 5"); MON_IN = os.environ.get("SC_MON_IN", INP)
AMP = 0.1
args = [a for a in sys.argv[1:] if not a.startswith("--")]
exe, out, buf = os.path.expanduser(args[0]), os.path.abspath(args[1]), int(args[2]); cases = args[3:]
latent = "--latent" in sys.argv
os.makedirs(out, exist_ok=True); say = Log(os.path.join(out, "result.txt"))
proc, port = launch(exe, os.path.join(out, "cfg"), os.path.join(out, "app.log")); sc = SC(port)
try:
    sc.ex("ui.audio_device", {"system": "CoreAudio", "output": DEV, "input": DEV, "sample_rate": SR, "buffer_size": buf})
    x = np.zeros(7 * SR); x[SR:6 * SR:SR] = AMP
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
    if latent:
        sc.ex("track.new", {"format": "mono", "kind": "audio", "name": "latent"})
        say("insert", json.dumps(sc.ex("mix.insert", {"track": "latent", "plugin": "maximizer"})))
    sess = os.path.join(out, "monitor.scraft"); sc.ex("session.save_as", {"path": sess}); time.sleep(1.5)
    d = sc.ex("ui.audio_device", {}); lat = d.get("latency") or {}
    rep = sum((lat.get(k) or {}).get("samples", 0) for k in ("input", "output"))
    say("device", json.dumps(d.get("device")), "latency", json.dumps(lat), "reported rt", rep)
    rows = []
    for case in cases:
        if case == "reapply":
            r = sc.ex("ui.audio_device", {"system": "CoreAudio", "output": DEV, "input": DEV, "sample_rate": SR, "buffer_size": buf}); time.sleep(2)
            say("reapply", json.dumps((r or {}).get("device")))
        if case in ("on", "off"):
            sc.ex("options.low_latency_monitoring", {"value": case == "on"})
        s0 = json.load(open(sess, encoding="utf-8")); before = {v["id"] for v in s0["sources"]}
        sc.ex("transport.rtz"); sc.ex("transport.record"); time.sleep(7.5); sc.ex("transport.stop"); time.sleep(2.5)
        sc.ex("session.save", {}); s = json.load(open(sess, encoding="utf-8"))
        flags = s.get("edit", {}).get("flags")
        srcs = {v["id"]: v for v in s["sources"]}
        tr = next(t for t in s["tracks"] if t["name"] == "cap")
        clips = [c for pl in tr["playlists"] for c in pl["clips"] if c["content"].get("Audio") and c["content"]["Audio"]["source"] not in before]
        if not clips: say(case, "no clip"); continue
        a = clips[0]["content"]["Audio"]; _, au = read_wav(os.path.join(os.path.dirname(sess), srcs[a["source"]]["path"]))
        y = np.abs(au[:, 0]); peaks = np.flatnonzero(y > AMP * 0.5)
        firsts = [p for i, p in enumerate(peaks) if i == 0 or p - peaks[i - 1] > SR // 2]
        trips = []
        for p in firsts:
            win = y[p + 16:p + SR // 2]; e = np.flatnonzero(win > AMP * 0.025)
            if len(e): trips.append(int(e[0]) + 16)
        row = {"case": case, "trips": trips, "added": [t - rep for t in trips], "peak_dbfs": round(20 * np.log10(max(y.max(), 1e-9)), 1), "llm_flag": (flags or {}).get("options.low_latency_monitoring") if isinstance(flags, dict) else flags}
        say(json.dumps(row)); rows.append(row)
    w = [l.strip()[:220] for l in open(os.path.join(out, "app.log"), errors="replace") if " WARN " in l or " ERROR " in l]
    say("WARN/ERROR", len(w)); [say("  ", l) for l in w[:10]]
    say("SUMMARY", json.dumps({"buf": buf, "reported": rep, "rows": rows}))
finally:
    stop_app(proc)
