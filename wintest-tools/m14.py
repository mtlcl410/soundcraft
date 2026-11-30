"""PT 補遺 #14: is recorded MIDI placed where the player heard it? (origin/main release build, UFX, Core Audio)

usage (under the UFX lock):
  python3 ~/sc-results4/ufx_lock.py ~/sc-venv/bin/python ~/sc-results4/m14/tools/m14.py <exe> <buffer> [<buffer> ...]

For each buffer size, one fresh app instance (own config dir) and one session at 48 kHz, 120 bpm:
  * track "keys" (instrument, input MIDI:*:m14src = a CoreMIDI virtual source this script owns), armed;
  * track "cap" (mono audio, input In 5, output none), armed: an in-band round trip of the click;
  * Click on, no count-off, no pre-roll. The click is summed into the main output; TotalMix mirrors Main to
    Out 3 and the cable takes Out 3 to In 5 (existing loopback; TotalMix is not touched).
Pass C (click): this script captures In 5 itself (sounddevice, PortAudio's ADC timestamps, mach host clock =
  time.perf_counter). From the clicks heard so far it predicts when the next click leaves the output and sends
  a note-on at that instant (busy-wait), i.e. a perfect player playing on the beats as heard. After the pass the
  real onset of that click is measured and the small send error is subtracted per note.
  offset = recorded note position - beat position (timeline samples), corrected by the send error.
Pass F (free, click off): notes at irregular times; transport.status is polled throughout to give the engine
  position E(t) (linear fit); offset_E = recorded - E(t_send). The same quantity is logged in pass C, so the
  two can be compared: does the placement rule depend on a click (it should not)?
Also: a self-loop through the same loopback (the script plays an impulse on playback 1/2 and finds it on In 5)
to check PortAudio's DAC/ADC timestamps, and Core Audio's reported latencies (probe `streams`).
"""
import json, os, subprocess, sys, threading, time
import numpy as np
import sounddevice as sd
import soundfile as sf
import mido
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from sclient import SC, launch

BASE = os.path.expanduser("~/sc-results4/overnight-1130/midi-latency/m14")
UFX = "Fireface UFX (23693403)"
SR = 48_000
BEAT = SR // 2          # 120 bpm
SRC = "m14src"
exe = os.path.expanduser(sys.argv[1])
bufs = [int(b) for b in sys.argv[2:]]
STAMP = os.environ.get("M14_TAG", "") + time.strftime("%Y%m%d-%H%M%S")
LOG = open(os.path.join(BASE, "logs", f"m14-{STAMP}.txt"), "a")
RES = {}
RUNNO = 0
import ctypes
_lib = ctypes.CDLL("/usr/lib/libSystem.dylib"); _lib.mach_absolute_time.restype = ctypes.c_uint64
class _TB(ctypes.Structure): _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]
_tb = _TB(); _lib.mach_timebase_info(ctypes.byref(_tb)); _TBF = _tb.numer / _tb.denom * 1e-9
def hosttime():
    """Absolute host time in seconds (mach_absolute_time), the clock PortAudio's Core Audio stamps use.
    (Python 3.9's perf_counter has a per-process zero point, so it is not used.)"""
    return _lib.mach_absolute_time() * _TBF
LK = threading.Lock()


def say(*a):
    s = " ".join(str(x) for x in a); print(s, flush=True); LOG.write(s + "\n"); LOG.flush()


class Capture:
    """In 5 of the UFX with a host time for every block (PortAudio inputBufferAdcTime)."""
    def __init__(self, seconds):
        self.buf = np.zeros(int(seconds * SR), dtype=np.float32); self.n = 0; self.blocks = []
        # Duplex (silent output) like selfloop(): PortAudio gives the ADC time of each input block.
        self.stream = sd.Stream(device=(UFX, UFX), channels=(5, 2), samplerate=SR, dtype="float32", callback=self.cb, blocksize=64)
        self.lock = threading.Lock()
    def cb(self, data, outdata, frames, t, status):
        outdata.fill(0)
        k = min(frames, len(self.buf) - self.n)
        if k > 0:
            self.buf[self.n:self.n + k] = data[:k, 4]
            with self.lock: self.blocks.append((self.n, t.inputBufferAdcTime, hosttime(), self.stream.time))
            self.n += k
    def time_of(self, i):
        """Host time (s) at which capture sample i was at the input jack (fit over all blocks: removes jitter)."""
        with self.lock: b = np.array(self.blocks[-4000:])
        a, c = np.polyfit(b[:, 0], b[:, 1], 1)
        return a * i + c
    def __enter__(self): self.stream.start(); return self
    def __exit__(self, *a): self.stream.stop(); self.stream.close()


def onsets(x, start=0, th=0.05, gap=4000):
    """Onsets (sample index) in x[start:] above th, refined back to 2 % of the burst's peak."""
    x = np.asarray(x[start:], dtype=np.float64); out, last = [], -10 ** 9
    for i in np.flatnonzero(np.abs(x) > th):
        if i - last > gap:
            pk = float(np.max(np.abs(x[i:i + 600]))); j = i
            while j > 0 and abs(x[j - 1]) > 0.02 * pk and i - j < 200: j -= 1
            out.append(start + j)
        last = i
    return out


def selfloop():
    """Impulses on playback 1/2 at known DAC times; their ADC time on In 5. Result: ADC - DAC (ms)."""
    res = []; state = {"n": 0, "next": None, "sent": []}
    rec = {"x": [], "t": []}
    def cb(indata, outdata, frames, t, status):
        outdata.fill(0)
        dac = t.outputBufferDacTime
        if state["next"] is None: state["next"] = dac + 0.3
        k = int(round((state["next"] - dac) * SR))
        if 0 <= k < frames and state["n"] < 8:
            outdata[k, 0] = outdata[k, 1] = 0.5
            state["sent"].append(dac + k / SR); state["n"] += 1; state["next"] += 0.25
        rec["x"].append(indata[:, 4].copy()); rec["t"].append(t.inputBufferAdcTime)
    try:
        with sd.Stream(device=(UFX, UFX), channels=(5, 2), samplerate=SR, dtype="float32", callback=cb, blocksize=64):
            time.sleep(2.8)
    except Exception as e:
        say("selfloop: failed", e); return None
    x = np.concatenate(rec["x"]); idx = np.cumsum([0] + [len(v) for v in rec["x"]])[:-1]
    a, c = np.polyfit(idx, np.array(rec["t"]), 1)
    on = onsets(x, th=0.05, gap=4000)
    for s in state["sent"]:
        ts = [a * o + c for o in on]
        if ts:
            d = min(ts, key=lambda v: abs(v - s)) - s
            if abs(d) < 0.05: res.append(d * 1e3)
    say(f"selfloop: impulses sent {len(state['sent'])}, found {len(res)}; ADC - DAC (ms):", [round(v, 3) for v in res])
    return float(np.median(res)) if res else None


def probe():
    p = os.path.expanduser("~/sc-results4/fixes/D/probe/streams")
    try: return subprocess.run([p, "Fireface UFX"], capture_output=True, text=True, timeout=20).stdout
    except Exception as e: return f"probe failed: {e}"


def notes_of(sess, track="keys"):
    s = json.load(open(sess, encoding="utf-8"))
    tr = next(t for t in s["tracks"] if t["name"] == track)
    out = []
    for pl in tr["playlists"]:
        for c in pl["clips"]:
            m = c["content"].get("Midi")
            if m is None: continue
            out.append((c, m))
    return s, out


def run(buf):
    global RUNNO; RUNNO += 1
    out = os.path.join(BASE, "run", f"b{buf}-{STAMP}-{RUNNO}"); os.makedirs(out, exist_ok=True)
    say(f"\n===== buffer {buf} =====")
    proc, port = launch(exe, os.path.join(out, "cfg"), os.path.join(out, "app.log"))
    sc = SC(port); ex = sc.ex
    try:
        ex("session.new", {"name": "m14", "sample_rate": SR})
        r = ex("ui.audio_device", {"system": "CoreAudio", "output": UFX, "input": UFX, "sample_rate": SR, "buffer_size": buf})
        say("ui.audio_device:", json.dumps(r)[:600])
        time.sleep(1.0)
        ins = sc.call("ui.inspect", {}).get("result") or {}
        lat = {k: v for k, v in ins.items() if "latenc" in k.lower() or k in ("audio", "device", "config")}
        say("ui.inspect latency-ish keys:", json.dumps(lat)[:600], "| all keys:", sorted(ins.keys())[:80])
        ex("track.new", {"kind": "instrument", "name": "keys"})
        ex("track.input", {"tracks": ["keys"], "input": f"MIDI:*:{SRC}"})
        ex("mix.record_arm", {"tracks": ["keys"], "value": True})
        ex("track.new", {"format": "mono", "kind": "audio", "name": "cap"})
        ex("track.input", {"tracks": ["cap"], "input": "In 5"})
        ex("track.output", {"tracks": ["cap"], "output": "none"})
        ex("mix.record_arm", {"tracks": ["cap"], "value": True})
        ex("options.countoff", {"value": False}); ex("options.pre_post_roll", {"value": False}); ex("options.loop_record", {"value": False})
        sess = os.path.join(out, "m14.scraft"); ex("session.save_as", {"path": sess, "replace": True}); time.sleep(0.5)
        pr = probe(); say("Core Audio probe (device-wide latency/safety; buffer is this probe process's own):\n" + pr)
        RES.setdefault(f"{buf}#{RUNNO}", {})["probe"] = pr
        for mode in ("C", "F"):
            passrun(sc, buf, mode, sess, out)
    finally:
        try: proc.terminate(); proc.wait(timeout=10)
        except Exception: proc.kill()


def passrun(sc, buf, mode, sess, out):
    ex = sc.ex
    click = mode == "C"
    ex("options.click", {"value": click})
    FAR = 80 * BEAT
    if click: ex("transport.rtz")
    else: ex("transport.locate", {"at": FAR})
    time.sleep(0.5)
    polls, sends = [], []
    N = 24 if click else 12
    with Capture(26) as cap:
        time.sleep(0.5)
        t_rec = hosttime(); ex("transport.record")
        say(f"[{mode}] transport.record sent at {t_rec:.4f}")
        stop = threading.Event()
        def poller():
            while not stop.is_set():
                with LK:
                    a = hosttime(); p = sc.ex("transport.status").get("position"); b = hosttime()
                polls.append(((a + b) / 2, p, b - a)); time.sleep(0.02)
        th = threading.Thread(target=poller, daemon=True); th.start()
        if click:
            # Wait for 4 clicks, then predict each next click's output time from the clicks heard so far.
            seen = []
            t_end = hosttime() + 6
            while len(seen) < 4 and hosttime() < t_end:
                time.sleep(0.02); seen = onsets(cap.buf[:cap.n])
            if len(seen) < 4: say(f"[{mode}] no clicks on In 5 ({len(seen)})"); stop.set(); ex("transport.stop"); return
            k = 0; last_beat = None
            while len(sends) < N:
                seen = onsets(cap.buf[:cap.n]); ts = np.array([cap.time_of(o) for o in seen])
                j = np.arange(len(ts)); a, c = np.polyfit(j, ts, 1)
                if not 0.45 < a < 0.55: say(f"[{mode}] bad click fit a={a}, ts={ts[:6]}"); break
                nxt = len(ts)
                while a * nxt + c < hosttime() + 0.05: nxt += 1
                if last_beat is not None and nxt <= last_beat: nxt = last_beat + 1
                target = a * nxt + c + (len(sends) % 10) * 2.5 / SR   # sub-tick dither, 0..22.5 samples (removed below)
                while hosttime() < target - 0.002: time.sleep(0.001)
                while hosttime() < target: pass
                t = hosttime(); OUT.send(mido.Message("note_on", note=60 + len(sends) % 12, velocity=100))
                sends.append((t, nxt, target)); last_beat = nxt
                time.sleep(0.1); OUT.send(mido.Message("note_off", note=60 + (len(sends) - 1) % 12, velocity=0))
        else:
            rng = np.random.default_rng(14)
            time.sleep(0.7)
            for i in range(N):
                time.sleep(0.3 + float(rng.uniform(0, 0.4)))
                t = hosttime(); OUT.send(mido.Message("note_on", note=72 + i % 12, velocity=100))
                sends.append((t, None, None))
                time.sleep(0.08); OUT.send(mido.Message("note_off", note=72 + i % 12, velocity=0))
        time.sleep(0.8)
        stop.set(); th.join(2)
        with LK: ex("transport.stop")
        time.sleep(1.0)
        n = cap.n
    sf.write(os.path.join(out, f"in5-{mode}.wav"), cap.buf[:n], SR)
    ex("session.save", {}); time.sleep(0.5)
    s, clips = notes_of(sess)
    clips = [cm for cm in clips if (cm[0]["start"] >= FAR) == (not click)]
    json.dump({"sends": sends, "polls": polls}, open(os.path.join(out, f"timing-{mode}.json"), "w"))
    # Engine position E(t): fit position vs host time over polls while moving (skip the first 0.3 s).
    P = np.array([(t, p) for t, p, d in polls if p and p > 0.3 * SR and d < 0.01])
    eA, eB = np.polyfit(P[:, 0], P[:, 1], 1)
    say(f"[{mode}] E(t) fit over {len(P)} polls: slope {eA:.2f} samples/s (expect {SR}); resid sd {np.std(P[:, 1] - (eA * P[:, 0] + eB)):.0f} samples")
    clip = clips[-1][0] if clips else None
    say(f"[{mode}] keys clips: {len(clips)}; last clip keys: {sorted(clip.keys()) if clip else None}")
    json.dump(clips[-1][1] if clips else None, open(os.path.join(out, f"midi-{mode}.json"), "w"))
    rec = recorded_onsets(clips)
    say(f"[{mode}] recorded note-ons (timeline samples): {rec}")
    r = {"sends": len(sends), "recorded": len(rec)}
    if len(rec) != len(sends): say(f"[{mode}] WARN: {len(sends)} sent, {len(rec)} recorded")
    offE = [R - (eA * t + eB) for R, (t, _, _) in zip(rec, sends)]
    r["offE"] = offE
    say(f"[{mode}] recorded - E(t_send) (samples): {[round(v) for v in offE]}; median {np.median(offE):.0f}")
    if click:
        x = cap.buf[:n]; on = onsets(x); ton = np.array([cap.time_of(o) for o in on])
        offs, errs = [], []
        for R, (t, nb, target) in zip(rec, sends):
            i = int(np.argmin(np.abs(ton - t))); err = t - ton[i]   # send time minus the real time the click left
            beat = round(R / BEAT) * BEAT
            offs.append(R - beat - err * SR); errs.append(err * 1e3)   # err includes the deliberate dither
        say(f"[{mode}] send - actual click time (ms): {[round(v, 3) for v in errs]}")
        say(f"[{mode}] OFFSET recorded - heard beat (samples, send error removed): {[round(v) for v in offs]}")
        r.update(offs=offs, errs=errs, med=float(np.median(offs)), sd=float(np.std(offs)))
        # Heard position H(t) from the click line, vs E(t): the engine runs ahead of the output by this much.
        bidx = [round((eA * tt + eB) / BEAT) for tt in ton]
        H = np.polyfit(ton, np.array(bidx) * BEAT, 1)
        mid = float(np.median(ton)); r["E_minus_H"] = float((eA * mid + eB) - np.polyval(H, mid))
        say(f"[{mode}] E(t) - H(t) at mid-pass: {r['E_minus_H']:.0f} samples (transport.status position vs heard)")
        # In-band round trip: the click as recorded on the audio track "cap".
        r["rt"] = rt_of(s, sess)
        say(f"[{mode}] audio take 'cap': click position - beat (samples) = {r['rt']}")
    RES.setdefault(f"{buf}#{RUNNO}", {})[mode] = r


SPT = SR * 60 / 120 / 960   # samples per tick: 960 ticks per quarter (craft-libs time TICKS_PER_QUARTER), 120 bpm


def recorded_onsets(clips):
    """Timeline positions (samples) of the note-ons of the clip: clip start (samples) + note start (ticks from
    the clip start; the session stores MIDI in ticks, rounded to the nearest tick = 25 samples here)."""
    if not clips: return []
    c, m = clips[-1]
    return sorted(c["start"] + n["start"] * SPT for n in m["sequence"]["notes"])


def rt_of(s, sess):
    tr = next(t for t in s["tracks"] if t["name"] == "cap")
    src = {v["id"]: v for v in s["sources"]}
    res = []
    for pl in tr["playlists"]:
        for c in pl["clips"]:
            a = c["content"].get("Audio")
            if not a: continue
            x, _ = sf.read(os.path.join(os.path.dirname(sess), src[a["source"]]["path"]), dtype="float32", always_2d=True)
            for o in onsets(x[:, 0]):
                at = c["start"] + (o - a.get("offset", 0))
                res.append(at - round(at / BEAT) * BEAT)
    return {"n": len(res), "median": float(np.median(res)) if res else None, "all": [int(v) for v in res[:30]]}


OUT = mido.open_output(SRC, virtual=True)
say(f"m14 start {STAMP}; exe {exe}; buffers {bufs}; clock = mach_absolute_time (absolute)")
say("git head:", subprocess.run(["git", "-C", os.environ.get("M14_HEAD_DIR", os.path.expanduser("~/sc-1893")), "log", "--oneline", "-1"], capture_output=True, text=True).stdout.strip())
RES["selfloop_ms"] = selfloop()
for b in bufs:
    try: run(b)
    except Exception as e:
        import traceback; say(f"buffer {b}: ERROR {e}\n{traceback.format_exc()}")
json.dump(RES, open(os.path.join(BASE, "logs", f"m14-{STAMP}.json"), "w"), indent=1, default=str)
say("done")
