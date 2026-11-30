"""Software monitor round trip across reopens, for the #1737 ring fix (TEST ONLY; macOS and Windows).

Method (as ~/sc-results4/overnight-1130/measure/tools/mon_reapply.py on the Mac): 5 pulses at -20 dBFS
on Main, 1 s apart; a "monitor" track on SC_IN at -20 dB with input monitoring on; a "cap" track
records SC_IN; each round trip = the first echo after a pulse in the take. Monitoring stays on for the
whole run. Expected round trip = the reported input + output latency (`latency` of ui.audio_device),
re-read after every reopen.

usage: python mon_ring.py <exe> <outdir> <buffer> [--heavy=K] <case> ...
cases, in order:
  base        a 7.5 s record pass
  reapply     an identical Apply (ui.audio_device), SC_WAIT s, then a pass
  buf:N       an Apply with buffer N, then a pass        rate:R   an Apply with rate R, then a pass
  reconnect   Playback Engine "Reconnect audio device" (ui.reconnect_audio if the head has it, else
              OCR + ui.click), then a pass
  wait:S      S seconds of monitoring, no pass
--heavy=K     K stereo tracks of -80 dBFS noise at -60 dB, each through room + plate reverb, 7-band EQ and
              compressor (no plugin latency), plus a CPU burner per core-2 during the passes.

env:
  SC_SYSTEM (CoreAudio | ASIO | WASAPI), SC_DEV (output and input), or SC_OUT_DEV + SC_IN_DEV, SC_IN ("In 5" / "In 3")
  SC_PRECONFIG=1   write ui.json so the device opens at launch (no Apply from the default device first)
  SC_RECONNECTS=N  manual Reconnects allowed in this run when the input is found dead before a pass
                   (latency.input not a number), default 0. ASIO4ALL: 1 (#1775 is not in #1737). Each one
                   is logged as MANUAL-RECONNECT; a dead input with none left is logged as INPUT-DEAD.
  SC_WAIT          seconds after an Apply or Reconnect before checking and recording (default 2)
  SC_OCR           macOS OCR tool (default ~/sc-results4/smoke/tools/ocr); on Windows `winocr` is used
After each pass, audio.health's `input` (ring_frames / ring_target / ring_trimmed) is recorded.
Writes result.txt (one JSON row per pass, then SUMMARY) and app.log into <outdir>."""
import json, os, re, socket, struct, subprocess, sys, time, wave
import numpy as np

SR = 48_000
SYSTEM = os.environ.get("SC_SYSTEM", "CoreAudio")
OUT_DEV = os.environ.get("SC_OUT_DEV") or os.environ.get("SC_DEV", "Fireface UFX (23693403)")
IN_DEV = os.environ.get("SC_IN_DEV") or os.environ.get("SC_DEV", "Fireface UFX (23693403)")
INP = os.environ.get("SC_IN", "In 5")
WAIT = float(os.environ.get("SC_WAIT", "2"))
RECONNECTS = int(os.environ.get("SC_RECONNECTS", "0"))
OCR = os.path.expanduser(os.environ.get("SC_OCR", "~/sc-results4/smoke/tools/ocr"))
AMP = 0.1
EVENTS = ("audio devices opened", "audio device reset", "input stream error", "audio stream error", "is not available", "monitor input was")

args = [a for a in sys.argv[1:] if not a.startswith("--")]
exe, out, buf = os.path.expanduser(args[0]), os.path.abspath(args[1]), int(args[2])
cases = args[3:]
heavy = next((int(a.split("=")[1]) for a in sys.argv if a.startswith("--heavy=")), 0)
os.makedirs(out, exist_ok=True)
LOG = open(os.path.join(out, "result.txt"), "a")


def say(*a):
    s = " ".join(x if isinstance(x, str) else json.dumps(x, default=str) for x in a)
    print(s, flush=True); LOG.write(s + "\n"); LOG.flush()


class SC:
    def __init__(self, port):
        self.s = socket.create_connection(("127.0.0.1", port), timeout=120)
        self.f = self.s.makefile("rwb"); self.n = 0

    def call(self, method, params=None):
        self.n += 1
        self.f.write((json.dumps({"id": self.n, "method": method, "params": params or {}}) + "\n").encode()); self.f.flush()
        return json.loads(self.f.readline().decode())

    def ex(self, command, params=None):
        r = self.call("engine.execute", {"command": command, "params": params or {}})
        if "error" in r and r.get("ok") is not True:
            raise RuntimeError(f"{command}: {r['error']}")
        return r.get("result", r)


def read_wav(path):
    """(rate, frames x channels float array) for PCM 16/24/32 and float 32 WAV/RF64."""
    b = open(path, "rb").read()
    assert b[:4] in (b"RIFF", b"RF64") and b[8:12] == b"WAVE", path
    i, fmt, data = 12, None, None
    while i + 8 <= len(b):
        cid, size = b[i:i + 4], struct.unpack("<I", b[i + 4:i + 8])[0]
        body = i + 8
        if cid == b"fmt ":
            fmt = struct.unpack("<HHIIHH", b[body:body + 16])
        elif cid == b"data":
            size = len(b) - body if size in (0, 0xFFFFFFFF) else size
            data = b[body:body + size]
        i = body + size + (size & 1)
    tag, ch, rate, _, align, bits = fmt
    if tag == 0xFFFE:  # extensible: the subformat's first two bytes are the tag
        tag = 3 if bits == 32 and b"\x03\x00\x00\x00\x00\x00\x10\x00" in b[:200] else 1
    n = len(data) // align
    if tag == 3:
        x = np.frombuffer(data[:n * align], "<f4").astype(np.float64)
    elif bits == 16:
        x = np.frombuffer(data[:n * align], "<i2") / 32768.0
    elif bits == 24:
        raw = np.frombuffer(data[:n * align], np.uint8).reshape(-1, 3)
        x = ((raw[:, 0].astype(np.int32) | raw[:, 1].astype(np.int32) << 8 | raw[:, 2].astype(np.int32) << 16) << 8 >> 8) / 8388608.0
    else:
        x = np.frombuffer(data[:n * align], "<i4") / 2147483648.0
    return rate, x.reshape(-1, ch)


def launch():
    cfg, log = os.path.join(out, "cfg"), os.path.join(out, "app.log")
    os.makedirs(cfg, exist_ok=True)
    if os.environ.get("SC_PRECONFIG") == "1":
        json.dump({"audio": {"system": SYSTEM, "output": OUT_DEV, "input": IN_DEV, "sample_rate": SR, "buffer_size": buf}}, open(os.path.join(cfg, "ui.json"), "w"))
    env = dict(os.environ, SOUNDCRAFT_CONFIG_DIR=cfg)
    for k in ("HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"):
        env[k] = "http://127.0.0.1:9"  # keeps the update check away
    proc = subprocess.Popen([exe, "--control", "0"], stdout=open(log, "w"), stderr=subprocess.STDOUT, env=env)
    for _ in range(120):
        time.sleep(0.5)
        m = re.search(r"SOUNDCRAFT_CONTROL_PORT=(\d+)", open(log, errors="replace").read())
        if m:
            return proc, int(m.group(1))
    proc.kill(); raise RuntimeError("no control port")


def stop(proc, sc):
    try:
        sc.call("app.quit", {}); proc.wait(timeout=15)
    except Exception:  # noqa: BLE001
        proc.terminate()
        try: proc.wait(timeout=8)
        except Exception: proc.kill()  # noqa: E701


def log_lines():
    p = os.path.join(out, "app.log")
    return open(p, encoding="utf-8", errors="replace").read().splitlines() if os.path.exists(p) else []


def ocr(path):
    if sys.platform == "win32":
        import winocr
        from PIL import Image
        r = winocr.recognize_pil_sync(Image.open(path), "en")
        return [(int(w["bounding_rect"]["x"]), int(w["bounding_rect"]["y"]), int(w["bounding_rect"]["width"]), int(w["bounding_rect"]["height"]), l["text"])
                for l in r["lines"] for w in l["words"][:1]]
    rows = []
    for line in subprocess.run([OCR, path], capture_output=True, text=True).stdout.splitlines():
        m = re.match(r"(-?\d+) (-?\d+) (\d+) (\d+)\t(.*)", line)
        if m:
            rows.append((*map(int, m.groups()[:4]), m.group(5)))
    return rows


proc, port = launch()
sc = SC(port)
cur = {"buf": buf, "rate": SR}
burners, left = [], RECONNECTS


def device(**kw):
    cur.update(kw)
    return sc.ex("ui.audio_device", {"system": SYSTEM, "output": OUT_DEV, "input": IN_DEV, "sample_rate": cur["rate"], "buffer_size": cur["buf"]})


def reported():
    d = sc.ex("ui.audio_device", {}); lat = d.get("latency") or {}
    live = isinstance((lat.get("input") or {}).get("samples"), (int, float))
    return sum((lat.get(k) or {}).get("samples") or 0 for k in ("input", "output")), d, live


def health():
    r = sc.call("audio.health", {}).get("result") or {}
    h = r.get("health") or {}
    return {"input": r.get("input"), "buffer_frames": r.get("buffer_frames"), "sample_rate": r.get("sample_rate"), "xruns": h.get("xruns"), "late": h.get("late_callbacks")}


def reconnect():
    if "ui.reconnect_audio" in json.dumps(sc.call("engine.commands", {}).get("result") or {}):
        sc.ex("ui.reconnect_audio", {}); return "command"
    from PIL import Image
    sc.call("ui.set", {"show_playback_engine": True}); time.sleep(1.2)
    p = os.path.join(out, f"pe-{int(time.time())}.png"); sc.call("ui.screenshot", {"path": p}); time.sleep(0.6)
    width = Image.open(p).width
    scale = width / ((sc.call("ui.inspect", {}).get("result") or {}).get("window_size") or [width])[0]
    hit = [r for r in ocr(p) if r[4].strip().startswith("Reconnect audio device")]
    if hit:
        x, y, w, h, _ = hit[0]
        sc.call("ui.click", {"x": (x + w / 2) / scale, "y": (y + h / 2) / scale}); time.sleep(1.0)
    sc.call("ui.set", {"show_playback_engine": False}); time.sleep(0.3)
    return "button" if hit else "button not found"


try:
    if os.environ.get("SC_PRECONFIG") != "1":
        device()
    time.sleep(WAIT)
    x = np.zeros(7 * SR); x[SR:6 * SR:SR] = AMP
    src = os.path.join(out, "pulses.wav")
    with wave.open(src, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(SR); w.writeframes((x * 32767).astype("<i2").tobytes())
    sc.ex("file.import_audio", {"path": src, "new_tracks": True, "at": 0})
    sc.ex("track.new", {"format": "mono", "kind": "audio", "name": "monitor"})
    sc.ex("track.input", {"tracks": ["monitor"], "input": INP})
    sc.ex("mix.volume", {"tracks": ["monitor"], "db": -20})
    sc.ex("mix.input_monitor", {"tracks": ["monitor"], "value": True})
    sc.ex("track.new", {"format": "mono", "kind": "audio", "name": "cap"})
    sc.ex("track.input", {"tracks": ["cap"], "input": INP})
    sc.ex("track.output", {"tracks": ["cap"], "output": "none"})
    sc.ex("mix.record_arm", {"tracks": ["cap"], "value": True})
    if heavy:
        noise = (np.random.default_rng(1).standard_normal((40 * SR, 2)) * 1e-4 * 32767).astype("<i2").tobytes()
        ok = 0
        for k in range(heavy):
            name = f"load{k}"; f = os.path.join(out, name + ".wav")
            with wave.open(f, "wb") as w:
                w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR); w.writeframes(noise)
            sc.ex("file.import_audio", {"path": f, "new_tracks": True, "at": 0})
            sc.ex("mix.volume", {"tracks": [name], "db": -60})
            for plug in ("room_reverb", "plate_reverb", "eq_7band", "compressor"):
                try:
                    sc.ex("mix.insert", {"track": name, "plugin": plug}); ok += 1
                except Exception as e:  # noqa: BLE001
                    say("insert", name, plug, "failed:", str(e)[:120])
        say("heavy", heavy, "tracks,", ok, "inserts")
    sess = os.path.join(out, "monitor.scraft"); sc.ex("session.save_as", {"path": sess}); time.sleep(1.5)
    rep, d, live = reported()
    say("device", json.dumps(d.get("device")), "latency", json.dumps(d.get("latency")), "reported rt", rep, "input live", live)
    say("health at start", json.dumps(health()))
    rows, seen = [], 0
    for case in cases:
        if case.startswith("wait:"):
            time.sleep(float(case[5:])); continue
        if case == "reapply":
            say("apply", json.dumps(device().get("device"))); time.sleep(WAIT)
        elif case.startswith("buf:"):
            say("apply", json.dumps(device(buf=int(case[4:])).get("device"))); time.sleep(WAIT)
        elif case.startswith("rate:"):
            say("apply", json.dumps(device(rate=int(case[5:])).get("device"))); time.sleep(WAIT)
        elif case == "reconnect":
            say("reconnect (scenario)", reconnect()); time.sleep(WAIT)
        rep, d, live = reported()
        if not live and left > 0:
            left -= 1
            say("MANUAL-RECONNECT", RECONNECTS - left, "of", RECONNECTS, "before", case, reconnect()); time.sleep(WAIT)
            rep, d, live = reported()
        if not live:
            say("INPUT-DEAD before", case, "(no Reconnect left)")
        lines = log_lines()
        for l in lines[seen:]:
            if any(e in l for e in EVENTS):
                say("   log:", l[-240:])
        seen = len(lines)
        if heavy:
            burners = [subprocess.Popen([sys.executable, "-c", "while True: pass"]) for _ in range(max(1, (os.cpu_count() or 4) - 2))]
        s0 = json.load(open(sess, encoding="utf-8")); before = {v["id"] for v in s0["sources"]}
        sc.ex("transport.rtz"); sc.ex("transport.record"); time.sleep(7.5); sc.ex("transport.stop"); time.sleep(2.5)
        for b in burners:
            b.kill()
        burners = []
        h = health()
        sc.ex("session.save", {}); s = json.load(open(sess, encoding="utf-8"))
        srcs = {v["id"]: v for v in s["sources"]}
        tr = next(t for t in s["tracks"] if t["name"] == "cap")
        clips = [c for pl in tr["playlists"] for c in pl["clips"] if c["content"].get("Audio") and c["content"]["Audio"]["source"] not in before]
        dev = d.get("device") or {}
        row = {"case": case, "t": time.strftime("%H:%M:%S"), "buf": dev.get("buffer_running", dev.get("buffer_size")), "rate": dev.get("sample_rate"),
               "input_live": live, "reported": rep, "trips": [], "added": [], "health": h}
        if clips:
            a = clips[0]["content"]["Audio"]; rate, au = read_wav(os.path.join(os.path.dirname(sess), srcs[a["source"]]["path"]))
            y = np.abs(au[:, 0]); peaks = np.flatnonzero(y > AMP * 0.5)
            firsts = [p for i, p in enumerate(peaks) if i == 0 or p - peaks[i - 1] > rate // 2]
            for p in firsts:
                win = y[p + 16:p + rate // 2]; e = np.flatnonzero(win > AMP * 0.025)
                if len(e): row["trips"].append(int(e[0]) + 16)  # noqa: E701
            row["added"] = [t - rep for t in row["trips"]]; row["take_rate"] = rate
            row["peak_dbfs"] = round(20 * np.log10(max(y.max(), 1e-9)), 1)
        else:
            row["note"] = "no clip"
        say(json.dumps(row)); rows.append(row)
    lines = log_lines()
    for l in lines[seen:]:
        if any(e in l for e in EVENTS):
            say("   log:", l[-240:])
    w = [l.strip()[:240] for l in lines if " WARN " in l or " ERROR " in l]
    say("WARN/ERROR", len(w)); [say("  ", l) for l in w[:20]]
    say("RECONNECTS used", RECONNECTS - left, "of", RECONNECTS)
    say("SUMMARY", json.dumps({"system": SYSTEM, "buf": buf, "reconnects_used": RECONNECTS - left, "rows": rows}))
finally:
    for b in burners:
        b.kill()
    stop(proc, sc)
