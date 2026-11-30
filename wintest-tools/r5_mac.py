"""CodeRabbit round 5, #1936 thread 4733399713: Record pressed again during an AUDIO count-off on the RME UFX.

Loop as in the audit harness (rec_procedures): the imported pulse track plays to Main, TotalMix mirrors Main to
Out 3, cable Out 3 -> In 5; "Gtr" records In 5, output none. Options > Count Off on, Click on (the click is on Main,
so it reaches In 5 during the count-off). Each pass: Record (Record Ready), Play, then Record again when the
count-off has the given ms left (bar 2 is its last 2 s). Expect: status "Punched out during the count-off: nothing
was recorded.", the transport plays on out of record after the count-off, and after Stop no clip, undo unchanged,
no new file. Then one pass punched out 2 s after the count-off: an ordinary punch-out clip.

usage (UFX lock, never double-wrapped; proxy env set so the update check fails quietly):
  HTTPS_PROXY=http://127.0.0.1:9 HTTP_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 \
  python3 ~/sc-results4/ufx_lock.py ~/sc-venv/bin/python3 r5_mac.py <exe> <outdir> [left_ms ...]
"""
import json, os, sys, time

AUDIT = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, AUDIT)
import rec_procedures as rp  # noqa: E402
from rec_procedures import REC, PLAY, STOP, SR  # noqa: E402

PUNCHED = "Punched out during the count-off: nothing was recorded."


def gtr_clips(st):
    return [c for pl in st["tracks"]["Gtr"]["playlists"] for c in pl["clips"]]


def main(exe, out, lefts):
    r = rp.Run(exe, out, "E1-audio-countoff-record-again")
    sc = r.sc
    time.sleep(2.0)
    r.shot("00-start")
    r.say("dialog at start:", sc.inspect().get("dialog"))
    r.setup()
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    sc.ok("options.countoff", {"value": True})
    sc.ok("options.click", {"value": True})
    sc.ok("options.pre_post_roll", {"value": False})
    sc.ok("edit.select", {"start": 0, "end": 0})
    time.sleep(0.5)
    r.say("transport:", json.dumps(r.transport()))
    for i, left_ms in enumerate(lefts):
        st0 = r.state()
        u0, f0 = st0["undo"], st0["files"]
        sc.click(*REC, settle=0.3)
        sc.click(*PLAY, settle=0.0)
        first, seen = None, None
        target = int(left_ms * SR / 1000)
        end = time.time() + 10
        while time.time() < end:
            t = r.transport()
            left = t.get("countoff_left") or 0
            if first is None and t.get("counting_off"):
                first = left
            if t.get("counting_off") and left <= target:
                seen = left
                break
            if first is not None and not t.get("counting_off"):
                break
            time.sleep(0.005)
        sc.click(*REC, settle=0.0)
        time.sleep(0.15)
        status_now = sc.status_line()
        t_now = r.transport()
        # Let the count-off end and the transport roll a while, out of record.
        time.sleep(left_ms / 1000 + 1.0)
        t_after = r.transport()
        button = sc.inspect().get("record_button")
        status_after = sc.status_line()
        sc.click(*STOP, settle=0.0)
        time.sleep(1.2)
        st = r.state()
        clips = gtr_clips(st)
        new_files = sorted(set(st["files"]) - set(f0))
        during = status_now == PUNCHED
        plays_on = bool(t_after.get("playing")) and not t_after.get("recording") and (t_after.get("position") or 0) > 0 \
            and button == "off"
        ok = (not clips) and st["undo"] == u0 and not new_files and plays_on and status_after == PUNCHED
        r.check(f"E1-{i + 1}", f"Record again with {left_ms} ms of the count-off left: nothing recorded, plays on out of record",
                ok if during else None,
                f"count-off {first} frames; left at last poll {seen}; right after: {json.dumps(t_now)} status {status_now!r}; "
                f"after the count-off: {json.dumps(t_after)} Record button {button!r} status {status_after!r}; after Stop: clips "
                f"{[(c['start'], c['len'], c['file']) for c in clips]}; undo {st['undo']!r} (was {u0!r}); new files {new_files}"
                + ("" if during else " (Record landed after the transport rolled)"))
    # Record again 2 s after the count-off: an ordinary punch-out.
    st0 = r.state()
    u0, f0 = st0["undo"], st0["files"]
    sc.click(*REC, settle=0.3)
    sc.click(*PLAY, settle=0.0)
    time.sleep(0.3)
    left = (r.transport().get("countoff_left") or 0) / SR
    time.sleep(left + 2.0)
    sc.click(*REC, settle=0.0)
    time.sleep(0.8)
    t_after = r.transport()
    status_after = sc.status_line()
    time.sleep(0.7)
    sc.click(*STOP, settle=0.0)
    time.sleep(2.0)
    st = r.state()
    clips = gtr_clips(st)
    new_files = sorted(set(st["files"]) - set(f0))
    pulses = r.pulses(clips[0]) if clips else []
    r.check("E1-punch-out", "Record again 2 s after the count-off: one clip from the start, undo Record, one new file, pulses, plays on",
            len(clips) == 1 and clips[0]["start"] == 0 and st["undo"] == "Record" and len(new_files) == 1 and len(pulses) >= 6
            and status_after.startswith("Recorded 1 clip") and bool(t_after.get("playing")) and not t_after.get("recording"),
            f"clips {[(c['start'], c['len'], c['file']) for c in clips]}; undo {st['undo']!r} (was {u0!r}); new files {new_files}; "
            f"pulses {len(pulses)} first {pulses[:3]}; after punch-out {json.dumps(t_after)} status {status_after!r}")
    r.res["files_at_end"] = st["files"]
    r.shot("99-end")
    r.done()


if __name__ == "__main__":
    exe, out = os.path.expanduser(sys.argv[1]), os.path.abspath(sys.argv[2])
    lefts = [int(x) for x in sys.argv[3:]] or [1800, 1400, 1000, 600, 200]
    main(exe, out, lefts)
    res = json.load(open(os.path.join(out, "E1-audio-countoff-record-again", "result.json")))
    failed = [c["id"] for c in res["checks"] if c["ok"] is False]
    info = [c["id"] for c in res["checks"] if c["ok"] is None]
    print("SUMMARY", len(res["checks"]), "checks; failed:", failed or "none", "; info:", info or "none", flush=True)
