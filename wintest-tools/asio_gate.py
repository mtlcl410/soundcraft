"""ASIO4ALL "no manual step" quick gate for the asio-auto test head (TEST ONLY).

Adapted from the #1737 + #1775 gate: scenarios s0 (first run) and s2 (Apply x3) added; the status
line is now judged (it must tell the truth within 2 s), and the log's new reset lines are read.

usage: python asio_gate.py <exe> <outdir> <scenario> [...]
  scenario: gate          one Apply (48k/256), then: did a driver reset arrive, on which stream and
                          how long after the open; did SoundCraft reopen by itself; is the input live;
                          then a 2 s take on SC_IN must hold the pulses.
            apply3_rates  after the first Apply has settled (12 s), three Applies within 10 s at
                          44.1k / 48k / 44.1k; after each: reset, reopen, input live; then a 2 s take.
            apply3_same   the same with 48k three times.
Environment: SC_SYSTEM (ASIO), SC_DEV ("ASIO4ALL v2"), SC_IN ("In 3"), SC_BUF (256).
No Reconnect is ever sent: the gate is that none is needed. Judged from data (log lines, the reported
input latency, the take's pulses), never from the status line, which can keep stale text.
            s0            FIRST RUN: fresh config, Apply ASIO4ALL in/out once, wait 3 s, arm In 3, press
                          Record ONCE (no retry), 2 s take; plus status checks.
            s2            Apply x3 (48k/256, about 2.5 s apart, no wait between), then a take; status
                          checks after each Apply.
Each scenario launches a fresh app (fresh config) and writes <outdir>/<scenario>/{log.txt,result.json,app.log}."""
import datetime, glob, json, os, re, sys, time
import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import sclib  # noqa: E402
from take_place import read_wav  # noqa: E402

SYSTEM = os.environ.get("SC_SYSTEM", "ASIO")
DEV = os.environ.get("SC_DEV", "ASIO4ALL v2")
IN = os.environ.get("SC_IN", "In 3")
BUF = int(os.environ.get("SC_BUF", "256"))
SR = 48_000
THRESH = 0.03
EVENT = re.compile(r"(audio devices opened|audio device reset|input stream error|audio stream error|audio device: |"
                   r"is not available|audio input not opened|Reopened idle ASIO|Cannot yet reopen)")


def stamp(line):
    m = re.match(r"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+)Z", line)
    if not m:
        return None
    return datetime.datetime.fromisoformat(m.group(1)).replace(tzinfo=datetime.timezone.utc).timestamp()


class Gate:
    def __init__(self, exe, out, name):
        self.dir = os.path.join(out, name)
        os.makedirs(self.dir, exist_ok=True)
        self.say = sclib.Log(os.path.join(self.dir, "log.txt"))
        self.proc, port = sclib.launch(exe, self.dir)
        self.sc = sclib.SC(port)
        self.res = {"scenario": name, "system": SYSTEM, "device": DEV, "input": IN, "applies": [], "checks": []}
        self.sess = os.path.join(self.dir, "s.scraft")
        self.seen = 0  # log lines already reported

    def check(self, cid, ok, detail):
        self.res["checks"].append({"id": cid, "ok": ok, "detail": detail})
        self.say(f"[{'PASS' if ok else 'FAIL' if ok is False else 'INFO'}] {cid}: {detail}")

    def log_lines(self):
        for p in glob.glob(os.path.join(self.dir, "cfg", "logs", "*.log")) + [os.path.join(self.dir, "app.log")]:
            if os.path.exists(p) and os.path.getsize(p) > 0:
                return open(p, encoding="utf-8", errors="replace").read().splitlines()
        return []

    def new_events(self):
        lines = self.log_lines()
        new = [l for l in lines[self.seen:] if EVENT.search(l)]
        self.seen = len(lines)
        return new

    def device(self, params=None):
        return self.sc.ex("ui.audio_device", params or {})

    def setup(self):
        """Pulse train on its own track to Main (so the loopback carries it) and a mono track on IN."""
        n = 20 * SR
        x = np.zeros((n, 2))
        for p in range(int(0.1 * SR), n, SR // 4):
            x[p, :] = 0.1
        import wave
        src = os.path.join(self.dir, "pulses.wav")
        with wave.open(src, "wb") as w:
            w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR)
            w.writeframes((x * 32767).astype("<i2").tobytes())
        self.sc.ok("file.import_audio", {"path": src, "new_tracks": True, "at": 0})
        self.sc.ok("track.new", {"format": "mono", "kind": "audio", "name": "Gtr"})
        self.sc.ok("track.input", {"tracks": ["Gtr"], "input": IN})
        self.sc.ok("track.output", {"tracks": ["Gtr"], "output": "none"})
        self.sc.ok("session.save_as", {"path": self.sess})
        time.sleep(1.0)

    def apply(self, rate, watch=3.0):
        """One Apply, then watch the log and the reported input latency for `watch` seconds."""
        self.new_events()
        t0 = time.time()
        r = self.device({"system": SYSTEM, "output": DEV, "input": DEV, "sample_rate": rate, "buffer_size": BUF})
        took = time.time() - t0
        polls = []
        while time.time() - t0 < took + watch:
            d = self.device()
            h = self.sc.call("audio.health", {}).get("result") or {}
            lat = d.get("latency") or {}
            polls.append({"t": round(time.time() - t0, 2), "input_latency": (lat.get("input") or {}).get("samples"),
                          "output_latency": (lat.get("output") or {}).get("samples"),
                          "device": (d.get("device") or {}).get("name"), "silent": (d.get("device") or {}).get("silent"),
                          "callbacks": (h.get("health") or {}).get("callbacks"), "status": self.sc.status_line()})
            time.sleep(0.1)
        events = self.new_events()
        a = self.judge(rate, r, took, polls, events, t0)
        self.res["applies"].append(a)
        return a

    def judge(self, rate, reply, took, polls, events, t0):
        opens = [(stamp(l), l) for l in events if "audio devices opened" in l]
        resets = [(stamp(l), l) for l in events if ("stream error" in l) and any(
            k in l.lower() for k in ("reset was requested", "resynchronization was requested", "sample rate changed"))]
        first_open = opens[0][0] if opens else None
        rel = lambda t: None if t is None or first_open is None else round((t - first_open) * 1000)  # noqa: E731
        reset_rows = [{"ms_after_apply": None if t is None else round((t - t0) * 1000), "ms_after_open": rel(t), "stream": "input" if "input stream error" in l else "output" if "audio stream error" in l else "?",
                       "line": l[-200:]} for t, l in resets]
        answered = [l for l in events if "audio device reset" in l]
        echoes = [l for l in answered if "the driver answering that open" in l]
        auto = [l for l in answered if "reopening the devices" in l]
        left = [l for l in answered if "left to the user" in l]
        reopened = len(opens) > 1
        last = polls[-1] if polls else {}
        a = {"rate": rate, "apply_s": round(took, 2), "device": (reply.get("device") or {}),
             "opens": [{"ms_after_apply": None if t is None else round((t - t0) * 1000), "ms_after_first": rel(t), "line": l[-160:]} for t, l in opens],
             "resets": reset_rows, "auto_reopen_lines": auto, "after_own_open_lines": echoes, "left_to_user_lines": left, "reopened_by_itself": reopened,
             "input_latency_end": last.get("input_latency"), "output_latency_end": last.get("output_latency"),
             "silent_end": last.get("silent"), "polls": polls, "events": events}
        self.say(f"Apply {rate}: {took:.2f}s; opens at {[o['ms_after_apply'] for o in a['opens']]} ms after the Apply; "
                 f"resets (stream, ms after the Apply, ms after the first open line) {[(x['stream'], x['ms_after_apply'], x['ms_after_open']) for x in reset_rows]}; "
                 f"auto-reopen {len(auto)} (of which after our own open {len(echoes)}); left to user {len(left)}; input latency at end {a['input_latency_end']}; silent {a['silent_end']}")
        for l in events:
            self.say("   log:", l[-220:])
        return a

    def take(self, seconds=2.0):
        """A take of `seconds` on Gtr; returns (clip count, pulses found, clip length s, status)."""
        sc = self.sc
        sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
        time.sleep(0.5)
        sc.ok("transport.rtz")
        sc.ok("transport.record")
        time.sleep(seconds)
        sc.ok("transport.stop")
        time.sleep(2.0)
        status = sc.status_line()
        sc.ex("session.save", {})
        time.sleep(0.5)
        s = json.load(open(self.sess, encoding="utf-8"))
        srcs = {v["id"]: v for v in s["sources"]}
        tr = next(t for t in s["tracks"] if t["name"] == "Gtr")
        clips = [c for pl in tr["playlists"] for c in pl["clips"] if c["content"].get("Audio")]
        if not clips:
            return 0, [], 0.0, status
        c = clips[-1]
        a = c["content"]["Audio"]
        rate, x = read_wav(os.path.join(os.path.dirname(self.sess), srcs[a["source"]]["path"]))
        seg = np.abs(x[a["offset"]:a["offset"] + c["length"], 0])
        pulses, last = [], -10 ** 9
        for i in np.flatnonzero(seg > THRESH):
            if i - last > rate // 10:
                pulses.append(round(int(i) / rate, 4))
            last = i
        return len(clips), pulses, round(c["length"] / rate, 3), status

    def judge_take(self, cid, seconds=2.0):
        n, pulses, length, status = self.take(seconds)
        self.res["take"] = {"clips": n, "pulses_s": pulses, "length_s": length, "status": status}
        want = int(seconds * 4) - 2
        self.check(cid, n >= 1 and len(pulses) >= want,
                   f"{n} clip(s), {length} s, {len(pulses)} pulses (need >= {want}) at {pulses[:10]}; status (info only): {status!r}")

    def judge_status(self, cid, a):
        """The status line 2 s after the Apply reply (and at the end of the watch) must not keep a
        device error once the input is live: no "unavailable", no "Use Reconnect", no "Reconnect it"."""
        bad = ("unavailable", "Use Reconnect", "Reconnect it", "Cannot record", "No audio input")
        polls = a["polls"]
        late = [p for p in polls if p["t"] >= a["apply_s"] + 2.0]
        stale = [p for p in late if p["status"] and any(b in p["status"] for b in bad)]
        shown = sorted({p["status"] for p in polls if p["status"]})
        ok = live(a) and not stale
        self.check(cid, ok, f"input live {live(a)}; statuses seen {shown}; error text still shown >= 2 s after the reply at {[p['t'] for p in stale][:5]}")

    def close(self):
        self.res["final_events"] = self.new_events()
        json.dump(self.res, open(os.path.join(self.dir, "result.json"), "w"), indent=1, default=str)
        sclib.stop(self.proc, self.sc)


def live(a):
    return a["input_latency_end"] is not None and not a["silent_end"]


def gate(g):
    g.setup()
    a = g.apply(SR, watch=6.0)
    g.check("G-RESET", None, f"driver resets after the Apply: {[(x['stream'], x['ms_after_open']) for x in a['resets']] or 'none'}")
    if a["resets"]:
        g.check("G-REOPEN", a["reopened_by_itself"] and not a["left_to_user_lines"],
                f"reopened by itself: {a['reopened_by_itself']} ({len(a['opens'])} opens at {[o['ms_after_first'] for o in a['opens']]} ms); "
                f"left to user: {len(a['left_to_user_lines'])}")
    else:
        g.check("G-REOPEN", None, "no reset arrived: no reopen needed")
    g.check("G-INPUT", live(a), f"input latency {a['input_latency_end']} samples, output silent {a['silent_end']}")
    g.judge_take("G-TAKE")


def apply3(g, rates):
    g.setup()
    first = g.apply(SR, watch=3.0)
    g.check("A3-FIRST", live(first), f"first Apply: input latency {first['input_latency_end']}")
    time.sleep(12)  # past the 10 s guard of any automatic reopen the first Apply caused
    g.new_events()
    t0 = time.time()
    for i, r in enumerate(rates):
        a = g.apply(r, watch=1.5)
        g.check(f"A3-{i + 1}", live(a) and not a["left_to_user_lines"],
                f"rate {r}: resets {[(x['stream'], x['ms_after_open']) for x in a['resets']] or 'none'}; opens {len(a['opens'])}; "
                f"left to user {len(a['left_to_user_lines'])}; input latency {a['input_latency_end']}")
    span = time.time() - t0
    g.check("A3-WINDOW", span <= 10.0 or None, f"three Applies in {span:.1f} s (aim: within 10 s; INFO when longer)")
    time.sleep(1.0)
    g.judge_take("A3-TAKE")


def s0(g):
    """First run: one Apply, then the user arms In 3 and presses Record once."""
    g.setup()
    a = g.apply(SR, watch=3.0)
    g.check("S0-RESET", None, f"driver resets after the Apply: {[(x['stream'], x['ms_after_apply']) for x in a['resets']] or 'none'}; "
            f"opens at {[o['ms_after_apply'] for o in a['opens']]} ms after the Apply; after our own open {len(a['after_own_open_lines'])}")
    g.check("S0-NO-LEFT", not a["left_to_user_lines"], f"left to user {len(a['left_to_user_lines'])} {a['left_to_user_lines'][:1]}")
    g.check("S0-INPUT", live(a), f"input latency {a['input_latency_end']} samples, output silent {a['silent_end']}")
    g.judge_status("S0-STATUS", a)
    g.judge_take("S0-TAKE")
    st = g.res["take"]["status"] or ""
    g.check("S0-RECORD-STATUS", "Cannot record" not in st and "No audio input" not in st, f"status after the take: {st!r}")


def s2(g):
    """Apply x3 at the same settings, about 2.5 s apart, from a fresh launch; a take after."""
    g.setup()
    for i in range(3):
        a = g.apply(SR, watch=2.5)
        g.check(f"S2-{i + 1}", live(a) and not a["left_to_user_lines"],
                f"resets {[(x['stream'], x['ms_after_apply']) for x in a['resets']] or 'none'}; opens {len(a['opens'])}; "
                f"after our own open {len(a['after_own_open_lines'])}; left to user {len(a['left_to_user_lines'])}; input latency {a['input_latency_end']}")
        g.judge_status(f"S2-{i + 1}-STATUS", a)
    time.sleep(1.0)
    g.judge_take("S2-TAKE")


if __name__ == "__main__":
    exe, out = sys.argv[1], os.path.abspath(sys.argv[2])
    for name in sys.argv[3:]:
        g = Gate(exe, out, name)
        try:
            if name == "gate":
                gate(g)
            elif name == "apply3_rates":
                apply3(g, [44_100, 48_000, 44_100])
            elif name == "s0":
                s0(g)
            elif name == "s2":
                s2(g)
            elif name == "apply3_same":
                apply3(g, [48_000, 48_000, 48_000])
            else:
                raise SystemExit(f"unknown scenario {name}")
        finally:
            g.close()
