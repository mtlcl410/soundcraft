"""#1768 after merging main (s0lidr0ck review 6411750619): Mac hands-on on the RME UFX, Core Audio 48 kHz / 256.

Loop: TRS cable Out 3 -> In 5 (Out 4 -> In 6). A stereo output path "Phones" on channels 3-4; a mono record track on
In 5 with no output records what reaches Out 3. Main stays silent (every source track's output is a path or none).
All input goes through the control port (engine commands); no CGEvents; macOS and TotalMix settings untouched.

usage (UFX lock, never double-wrapped):
  python3 ~/sc-results4/ufx_lock.py ~/sc-venv/bin/python3 h1768.py <exe> <outdir> <scenario ...>
scenarios:
  H1  routing to a named path: a pulse track on "Phones" is heard on In 5; with the path moved to channel 7 it is not;
      moved back it is again
  H2  send-to-path timing: a dry send to "Phones" and a send through a latent aux (compressor, 5 ms lookahead) returning
      onto "Phones" carry the same pulses. Delay compensation on: one onset per pulse (the dry send waits); off: two
      onsets about 240 samples apart (control)
  H3  a path sharing the main path's channels: a mono path "Cue" on channel 1, a pulse track on Main and a send of the
      same pulses to "Cue", a compressor (5 ms lookahead) on the master fader. Needs the main mix to reach the loopback
      input (on this rig the interface's own mixer mirrors the main outputs to Out 3); without it the run says INFO.
      Delay compensation on: one onset per pulse; off: two (control)

Other rigs (Windows): SC_SYSTEM, SC_DEV / SC_OUT_DEV / SC_IN_DEV and SC_IN as in rec_procedures.py, plus
SC_PATH_FIRST (zero-based first channel of "Phones", default 2) and SC_CUE_FIRST (of "Cue", default 0).
"""
import json, os, re, sys, time
import numpy as np

sys.path.insert(0, os.path.expanduser("~/sc-results4/audit/tools"))
import sclib  # noqa: E402
import rec_procedures as rp  # noqa: E402

# Newer main asks control connections to sign in with the token the app prints (as m1937.py does).
_launch, _init, TOKEN = sclib.launch, sclib.SC.__init__, {}


def _auth_launch(exe, rundir):
    proc, port = _launch(exe, rundir)
    for _ in range(20):
        m = re.search(r"SOUNDCRAFT_CONTROL_TOKEN_FILE=(\S+)", open(os.path.join(rundir, "app.log"), errors="replace").read())
        if m:
            TOKEN[port] = open(m.group(1)).read().strip()
            break
        time.sleep(0.1)
    return proc, port


def _auth_init(self, port, *a, **k):
    _init(self, port, *a, **k)
    if port in TOKEN:
        self.call("auth", {"token": TOKEN[port]})


sclib.launch, sclib.SC.__init__ = _auth_launch, _auth_init

SR = 48_000
THRESH = float(os.environ.get("SC_THRESH", "0.01"))
PATH_FIRST = int(os.environ.get("SC_PATH_FIRST", "2"))
CUE_FIRST = int(os.environ.get("SC_CUE_FIRST", "0"))


def setup(r, sources):
    """Device, the Phones path on Out 3-4, pulse tracks `sources` (output none), and Rec on In 5 (armed, output none)."""
    sc = r.sc
    d = sc.ex("ui.audio_device", {"system": rp.SYSTEM, "output": rp.OUT_DEV, "input": rp.IN_DEV, "sample_rate": SR, "buffer_size": 256})
    r.say("device:", json.dumps(d.get("device")))
    sc.ok("setup.io", {"action": "create_output", "name": "Phones", "format": "stereo", "first_channel": PATH_FIRST})
    for name in sources:
        src = os.path.join(r.dir, f"{name}.wav")
        rp.write_source(src, seconds=8.0)
        sc.ok("file.import_audio", {"path": src, "new_tracks": True, "at": 0})
    tracks = [t["name"] for t in (sc.call("session.inspect", {}).get("result") or {}).get("tracks", [])]
    r.say("tracks after import:", tracks)
    for name in sources:
        sc.ok("track.output", {"tracks": [name], "output": "none"})
    sc.ok("track.new", {"format": "mono", "kind": "audio", "name": "Rec"})
    sc.ok("track.input", {"tracks": ["Rec"], "input": rp.IN})
    sc.ok("track.output", {"tracks": ["Rec"], "output": "none"})
    sc.ok("session.save_as", {"path": r.sess})
    time.sleep(1.0)


def take(r, seconds=2.6):
    """Record Rec from the start for `seconds`; returns In 5's samples over the take's span (timeline-aligned)."""
    sc = r.sc
    sc.ok("mix.record_arm", {"tracks": ["Rec"], "value": True})
    sc.ok("transport.rtz", {})
    sc.ok("transport.record", {})
    if not r.transport().get("playing"):
        sc.ok("transport.play", {})
    time.sleep(seconds)
    sc.ok("transport.stop", {})
    time.sleep(2.5)
    sc.ok("mix.record_arm", {"tracks": ["Rec"], "value": False})
    clips = r.clips("Rec")
    c = max(clips, key=lambda c: c["start"]) if clips else None
    if not c:
        return None
    _, x = rp.read_wav(os.path.join(r.dir, c["file"]))
    seg = x[c["offset"]:c["offset"] + c["len"], 0]
    sc.ok("edit.undo", {})  # the next take starts from an empty playlist again
    time.sleep(0.4)
    return seg


def onsets(seg, every=int(0.25 * SR)):
    """Per pulse period: the clusters of samples above THRESH (start, peak) split at gaps over 20 samples."""
    out = []
    for p0 in range(0, len(seg) - every, every):
        w = np.abs(seg[p0:p0 + every])
        idx = np.flatnonzero(w > THRESH)
        if len(idx) == 0:
            continue
        clusters, start, last = [], idx[0], idx[0]
        for i in idx[1:]:
            if i - last > 20:
                clusters.append((int(start + p0), float(w[start:last + 1].max())))
                start = i
            last = i
        clusters.append((int(start + p0), float(w[start:last + 1].max())))
        out.append(clusters)
    return out


def H1(exe, out):
    r = rp.Run(exe, out, "H1-route-to-named-path")
    sc = r.sc
    setup(r, ["tone"])
    sc.ok("track.output", {"tracks": ["tone"], "output": "Phones"})
    res = {}
    for label, first in [("ch3", PATH_FIRST), ("ch7", PATH_FIRST + 4), ("ch3-again", PATH_FIRST)]:
        sc.ok("setup.io", {"action": "set_output", "name": "Phones", "first_channel": first})
        seg = take(r)
        n = sum(1 for c in onsets(seg)) if seg is not None else None
        peak = float(np.abs(seg).max()) if seg is not None else None
        res[label] = (n, peak)
        r.say(f"{label}: periods with a pulse on {rp.IN} = {n}, peak {peak}")
    r.check("H1a", "a track routed to Phones (Out 3-4) is heard on In 5", bool(res["ch3"][0] and res["ch3"][0] >= 8), str(res["ch3"]))
    r.check("H1b", "Phones moved to channel 7: nothing on In 5", res["ch7"][0] == 0, str(res["ch7"]))
    r.check("H1c", "moved back to channel 3: heard again", bool(res["ch3-again"][0] and res["ch3-again"][0] >= 8), str(res["ch3-again"]))
    r.res["levels"] = res
    r.done()


def timing_runs(r, controls=(("dc-on", True), ("dc-off", False), ("dc-on-again", True))):
    sc, res = r.sc, {}
    for label, dc in controls:
        sc.ok("setup.playback_engine", {"delay_compensation": dc})
        seg = take(r)
        per = onsets(seg) if seg is not None else []
        counts = [len(c) for c in per]
        gaps = [c[1][0] - c[0][0] for c in per if len(c) >= 2]
        peaks = [round(max(p for _, p in c), 4) for c in per]
        res[label] = {"periods": len(per), "onsets_per_pulse": sorted(set(counts)), "gap_samples": sorted(set(gaps))[:6],
                      "peak_median": float(np.median(peaks)) if peaks else None}
        r.say(f"{label}: {json.dumps(res[label])}")
    return res


def judge(r, res, prefix, what):
    on, off, on2 = res["dc-on"], res["dc-off"], res["dc-on-again"]
    r.check(f"{prefix}a", f"delay compensation on: {what} arrive as one onset per pulse",
            on["periods"] >= 8 and on["onsets_per_pulse"] == [1], json.dumps(on))
    r.check(f"{prefix}b", "control, delay compensation off: two onsets per pulse, about 240 samples apart",
            off["periods"] >= 8 and off["onsets_per_pulse"] == [2] and all(200 <= g <= 280 for g in off["gap_samples"]), json.dumps(off))
    r.check(f"{prefix}c", "on again: one onset, about twice one path's peak",
            on2["onsets_per_pulse"] == [1] and bool(on2["peak_median"] and off["peak_median"]) and on2["peak_median"] > 1.6 * off["peak_median"],
            json.dumps(on2))


def H3(exe, out):
    r = rp.Run(exe, out, "H3-send-to-a-path-on-the-main-channels")
    sc = r.sc
    setup(r, ["main", "cue"])
    sc.ok("setup.io", {"action": "create_output", "name": "Cue", "format": "mono", "first_channel": CUE_FIRST})
    sc.ok("track.output", {"tracks": ["main"], "output": "main"})
    sc.ok("mix.send", {"track": "cue", "slot": 0, "output": "Cue", "level_db": 0.0})
    master = [t["name"] for t in (sc.call("session.inspect", {}).get("result") or {}).get("tracks", []) if t.get("kind") in ("master", "Master")]
    if not master:
        sc.ok("track.new", {"kind": "master", "name": "Master 1"})
        master = ["Master 1"]
    sc.ok("mix.insert", {"track": master[0], "slot": "a", "plugin": "compressor", "params": {"lookahead": 5.0, "ratio": 1.0}})
    probe = take(r)
    if probe is None or not onsets(probe):
        r.check("H3", "the main mix does not reach the loopback input on this rig", None, "no pulses recorded")
        r.done()
        return
    res = timing_runs(r)
    judge(r, res, "H3", "the main mix and the send to a path on its channels")
    r.res["timing"] = res
    r.done()


def H2(exe, out):
    r = rp.Run(exe, out, "H2-send-to-path-timing")
    sc = r.sc
    setup(r, ["dry", "wet"])
    sc.ok("mix.new_bus", {"name": "Verb Bus"})
    sc.ok("track.new", {"format": "stereo", "kind": "aux", "name": "Verb"})
    sc.ok("track.input", {"tracks": ["Verb"], "input": "Verb Bus"})
    sc.ok("track.output", {"tracks": ["Verb"], "output": "Phones"})
    sc.ok("mix.insert", {"track": "Verb", "slot": "a", "plugin": "compressor", "params": {"lookahead": 5.0, "ratio": 1.0}})
    sc.ok("mix.send", {"track": "dry", "slot": 0, "output": "Phones", "level_db": 0.0})
    sc.ok("mix.send", {"track": "wet", "slot": 0, "bus": "Verb Bus", "level_db": 0.0})
    sess = sclib.saved(sc, r.sess)
    r.say("routes:", json.dumps({t["name"]: {"out": t["mixer"]["output"], "sends": [s and s["target"] for s in t["mixer"]["sends"][:1]]}
                                 for t in sess["tracks"]}))
    res = timing_runs(r)
    judge(r, res, "H2", "the dry send and the aux return")
    r.res["timing"] = res
    r.done()


if __name__ == "__main__":
    exe, out = sys.argv[1], sys.argv[2]
    os.makedirs(out, exist_ok=True)
    for name in sys.argv[3:]:
        globals()[name](exe, out)
