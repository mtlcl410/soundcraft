"""TEST-ONLY (wintest/diag-mix-blocks, never a PR): measure device callback sizes against mix render
block sizes, through the control port, on any OS. Needs the diag build of this branch.

usage: python diag_mix_blocks.py <soundcraft exe> <out dir> --system <CoreAudio|WASAPI|ASIO> --device <name part>
                                 [--sizes 32,64,...] [--session-rate 48000] [--loop START,END] [--seconds 5]

Per size: setup.playback_engine {buffer_size}, play a session with one audio clip and one instrument
track (all track outputs none, click off) for --seconds, then read audio.health (with
SOUNDCRAFT_DIAG_BLOCKS=1 it carries `diag_blocks`: callback / fill / render frame histograms)."""
import argparse, json, math, os, re, socket, struct, subprocess, sys, time, wave

ap = argparse.ArgumentParser()
ap.add_argument("exe"); ap.add_argument("out")
ap.add_argument("--system", required=True); ap.add_argument("--device", required=True)
ap.add_argument("--sizes", default="32,64,128,256,512,1024")
ap.add_argument("--session-rate", type=int, default=48000)
ap.add_argument("--device-rate", type=int, default=48000)
ap.add_argument("--loop"); ap.add_argument("--seconds", type=float, default=5.0)
a = ap.parse_args()
out = os.path.abspath(a.out)
os.makedirs(out, exist_ok=True)
logf = open(os.path.join(out, "steps.txt"), "a", encoding="utf-8")


def say(*x):
    s = " ".join(str(v) for v in x)
    print(s, flush=True); logf.write(s + "\n"); logf.flush()


class SC:
    def __init__(self, port):
        self.f = socket.create_connection(("127.0.0.1", port), timeout=60).makefile("rwb")
        self.n = 0

    def call(self, m, p=None):
        self.n += 1
        self.f.write((json.dumps({"id": self.n, "method": m, "params": p or {}}) + "\n").encode()); self.f.flush()
        return json.loads(self.f.readline().decode())

    def ex(self, c, p=None):
        r = self.call("engine.execute", {"command": c, "params": p or {}})
        if not r.get("ok", True):
            raise RuntimeError(f"{c}: {r.get('error')}")
        return r.get("result", r)

    def try_ex(self, c, p=None):
        r = self.call("engine.execute", {"command": c, "params": p or {}})
        return (bool(r.get("ok", True)), r.get("result") if r.get("ok", True) else r.get("error"))


wav = os.path.join(out, "tone6s.wav")
with wave.open(wav, "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000)
    w.writeframes(b"".join(struct.pack("<h", int(8000 * math.sin(2 * math.pi * 440 * i / 48000))) for i in range(6 * 48000)))
mid = os.path.join(out, "notes.mid")
trk = b"".join(bytes([0, 0x90, 60 + k, 100, 0x83, 0x60, 0x80, 60 + k, 0]) for k in range(8)) + b"\x00\xff\x2f\x00"
open(mid, "wb").write(b"MThd" + struct.pack(">IHHH", 6, 0, 1, 480) + b"MTrk" + struct.pack(">I", len(trk)) + trk)

applog = os.path.join(out, "app.log")
env = dict(os.environ, SOUNDCRAFT_CONFIG_DIR=os.path.join(out, "cfg"), SOUNDCRAFT_DIAG_BLOCKS="1", RUST_LOG="info")
proc = subprocess.Popen([a.exe, "--control", "0"], stdout=open(applog, "w"), stderr=subprocess.STDOUT, env=env)
port = None
for _ in range(120):
    time.sleep(0.5)
    m = re.search(r"SOUNDCRAFT_CONTROL_PORT=(\d+)", open(applog, errors="replace").read())
    if m:
        port = int(m.group(1)); break
if not port:
    proc.kill(); sys.exit("no control port; see " + applog)
sc = SC(port)
results = []
try:
    lst = sc.ex("ui.audio_device", {"list": True})
    sysd = next((s for s in lst.get("systems", []) if (s.get("name") or s.get("system")) == a.system), None)
    if not sysd:
        sys.exit(f"no system {a.system}: {[s.get('name') or s.get('system') for s in lst.get('systems', [])]}")
    names = lambda k: [x.get("name") if isinstance(x, dict) else x for x in sysd.get(k, [])]
    dev = next((n for n in names("outputs") if a.device.lower() in n.lower()), None)
    if not dev:
        sys.exit(f"no output matching {a.device!r}: {names('outputs')}")
    inp = dev if dev in names("inputs") else None
    d = sc.ex("ui.audio_device", {"system": a.system, "output": dev, "input": inp, "sample_rate": a.device_rate})
    say("device:", json.dumps(d.get("device"))[:400])
    sc.ex("session.new", {"name": "diag", "sample_rate": a.session_rate})
    sc.ex("options.click", {"value": False})
    sc.ex("file.import_audio", {"path": wav, "new_tracks": True, "at": 0})
    sc.ex("file.import_midi", {"path": mid, "new_tracks": True, "at": 0})
    tracks = sc.call("session.inspect", {"detail": "summary"})["result"]["tracks"]
    ids = [t["id"] for t in tracks]
    sc.ex("track.output", {"tracks": ids, "output": "none"})
    say("tracks:", [(t.get("name"), t.get("kind"), len(t.get("clips") or [])) for t in tracks], "outputs none, click off")
    if a.loop:
        s0, s1 = (int(x) for x in a.loop.split(","))
        sc.ex("edit.select", {"tracks": ids, "start": s0, "end": s1}); sc.ex("options.loop_playback", {"value": True})
        say("loop", s0, s1)
    for b in [int(x) for x in a.sizes.split(",")]:
        rep = sc.try_ex("setup.playback_engine", {"buffer_size": b})
        say(f"\n== buffer {b}: setup.playback_engine ->", json.dumps(rep)[:500])
        time.sleep(1.5)
        if not a.loop:
            sc.ex("transport.locate", {"at": 0})
        time.sleep(0.3)
        sc.call("audio.health", {"reset": True})
        sc.ex("transport.play")
        time.sleep(a.seconds)
        h = sc.call("audio.health")["result"]
        sc.ex("transport.stop")
        time.sleep(0.5)
        row = {"requested": b, "reply": rep, **{k: h.get(k) for k in ("device", "sample_rate", "buffer_frames", "health", "diag_blocks")}}
        results.append(row)
        say("audio.health:", json.dumps({k: row[k] for k in ("buffer_frames", "sample_rate", "health", "diag_blocks")}))
finally:
    json.dump(results, open(os.path.join(out, "results.json"), "w"), indent=1)
    try:
        sc.call("app.quit")
    except Exception:
        pass
    try:
        proc.wait(10)
    except subprocess.TimeoutExpired:
        proc.kill()
    warns = [l.strip()[:240] for l in open(applog, errors="replace") if " WARN " in l or " ERROR " in l]
    say("WARN/ERROR lines:", len(warns)); [say("  " + l) for l in warns]
