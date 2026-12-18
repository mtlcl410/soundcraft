"""Which inputs hear what: tone routed to none / Phones ch3 / Phones ch7 / main; peaks on In 1..8 (diagnostic)."""
import json, os, sys, time
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import h1768 as h  # noqa: E402  (installs the token sign-in)
rp, sclib = h.rp, h.sclib

def main(exe, out):
    r = rp.Run(exe, out, "diag-inputs")
    sc = r.sc
    h.setup(r, ["tone"])
    names = [f"I{n}" for n in range(1, 9)]
    for n, name in enumerate(names, 1):
        sc.ok("track.new", {"format": "mono", "kind": "audio", "name": name})
        sc.ok("track.input", {"tracks": [name], "input": f"In {n}"})
        sc.ok("track.output", {"tracks": [name], "output": "none"})
    res = {}
    for label, route, first in [("none", "none", 2), ("phones-ch3", "Phones", 2), ("phones-ch7", "Phones", 6), ("main", "main", 2)]:
        sc.ok("setup.io", {"action": "set_output", "name": "Phones", "first_channel": first})
        sc.ok("track.output", {"tracks": ["tone"], "output": route})
        sc.ok("mix.record_arm", {"tracks": names, "value": True})
        sc.ok("transport.rtz", {})
        sc.ok("transport.record", {})
        if not r.transport().get("playing"):
            sc.ok("transport.play", {})
        time.sleep(2.0)
        sc.ok("transport.stop", {})
        time.sleep(2.5)
        sc.ok("mix.record_arm", {"tracks": names, "value": False})
        peaks = {}
        for name in names:
            cl = r.clips(name)
            if cl:
                c = max(cl, key=lambda c: c["start"])
                _, x = rp.read_wav(os.path.join(r.dir, c["file"]))
                peaks[name] = round(float(np.abs(x[c["offset"]:c["offset"] + c["len"], 0]).max()), 4)
        res[label] = peaks
        r.say(label, json.dumps(peaks))
        sc.ok("edit.undo", {})
        time.sleep(0.4)
    r.res["peaks"] = res
    r.done()

if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
