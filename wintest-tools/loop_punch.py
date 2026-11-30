"""Record during Loop Playback (Pro Tools Reference Guide p.801: Loop Playback is ignored when recording; only
Loop Record loops while recording). UFX loop as in rec_procedures.py (Out 3 -> In 5), injected input only.

usage: python3 ~/sc-results4/ufx_lock.py ~/sc-venv/bin/python3 loop_punch.py <exe> <outdir> [scenario ...]
Scenarios: punch_normal, punch_quickpunch, punch_trackpunch, from_stop."""
import json, os, sys, time
import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rec_procedures as rp  # noqa: E402

SR = rp.SR
EVERY = 0.3      # 2 s loop is not a multiple of 0.3 s: audio laid out in a line after a wrap lands off the grid
LOOP = (3.0, 5.0)


def write_source(path, seconds=20.0, every=EVERY):
    """Pulses every `every` s from 0.1 s; amplitude 0.04 + 0.02 * floor(t) tells which source second a pulse is from."""
    n = int(seconds * SR)
    x = np.zeros((n, 2))
    for p in range(int(0.1 * SR), n, int(every * SR)):
        x[p, :] = 0.04 + 0.02 * int(p / SR)
    import wave
    with wave.open(path, "wb") as w:
        w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR)
        w.writeframes((x * 32767).astype("<i2").tobytes())


rp.write_source = write_source
s = rp.s


def pulse_table(r, clip):
    """(timeline sample, seconds, phase on the 0.3 s grid in ms, peak amplitude) for each pulse in the clip."""
    _, x = rp.read_wav(os.path.join(r.dir, clip["file"]))
    seg = x[clip["offset"]:clip["offset"] + clip["len"], 0]
    out, last = [], -10 ** 9
    for i in np.flatnonzero(np.abs(seg) > rp.THRESH):
        if i - last > 400:
            pk = float(np.max(np.abs(seg[i:i + 64])))
            t = int(i) + clip["start"]
            ph = ((t - int(0.1 * SR)) % int(EVERY * SR)) / SR * 1000
            out.append((t, round(t / SR, 3), round(ph, 1), round(pk, 3)))
        last = i
    return out


def wraps(trace):
    return [(a, b) for a, b in zip(trace, trace[1:]) if (a[3] or 0) > (b[3] or 0) + s(0.5)]


def base_take(r, sc):
    """A take 0-12 s on Gtr (Loop Playback off), so we see what a later pass overwrites."""
    sc.ok("options.loop_playback", {"value": False})
    sc.ok("edit.select_none", {})
    sc.ok("transport.rtz", {})
    sc.ok("transport.record", {})
    time.sleep(0.3)
    if not r.transport().get("playing"):
        sc.ok("transport.play", {})
    r.wait_pos(s(12.0))
    sc.ok("transport.stop", {})
    time.sleep(2.5)
    return r.clips("Gtr")


def punch(exe, out, name, mode_cmd):
    r = rp.Run(exe, out, name)
    sc = r.sc
    r.setup()
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    sc.ok("options.pre_post_roll", {"value": False})
    base = base_take(r, sc)
    r.check("LP-BASE", "Base take 0-12 s on Gtr", None, f"{[(c['name'], c['start'], c['len'], c['file']) for c in base]}")
    files0 = r.state()["files"]
    if mode_cmd:
        res = sc.ex(mode_cmd, {"value": True})
        r.check("LP-MODE", f"{mode_cmd} on", None, json.dumps(res))
    sc.ok("options.loop_playback", {"value": True})
    sc.ok("edit.select", {"tracks": ["Gtr"], "start": s(LOOP[0]), "end": s(LOOP[1])})
    # LP_CMD=1: transport commands instead of Transport clicks (a modal such as "Update available" eats clicks).
    use_cmd = os.environ.get("LP_CMD") == "1"
    sc.ok("transport.play", {}) if use_cmd else sc.click(*rp.PLAY, settle=0.0)
    pre = []
    t0 = time.time()
    while time.time() - t0 < 10:
        st = r.transport()
        pre.append((round(time.time() - t0, 3), st.get("playing"), st.get("recording"), st.get("position")))
        if (st.get("position") or 0) >= s(3.8) and st.get("playing"):
            break
        time.sleep(0.01)
    sc.ok("transport.record", {}) if use_cmd else sc.click(*rp.REC, settle=0.0)
    at_click = r.transport()
    time.sleep(0.15)
    status_rec = sc.status_line()
    r.shot("after-record")
    trace = r.watch(6.0)
    r.shot("before-stop")
    sc.ok("transport.stop", {})
    time.sleep(3.0)
    status_stop = sc.status_line()
    st = r.state()
    clips = sorted(r.clips("Gtr"), key=lambda c: c["start"])
    new_files = [f for f in st["files"] if f not in files0]
    newc = [c for c in clips if not any(c["file"] == b["file"] for b in base)]
    oldc = [c for c in clips if any(c["file"] == b["file"] for b in base)]
    rec_on = [x for x in trace if x[2]]
    w = wraps(trace)
    r.res["trace_pre"] = pre
    r.res["trace"] = trace
    r.res["clips_after"] = clips
    r.check("LP-CLICK", "Transport at the Record click", None, json.dumps(at_click))
    r.check("LP-STATUS-REC", "Status line after Record", None, status_rec)
    r.check("LP-RECORDING", "Recording during the 6 s", None, f"{len(rec_on)}/{len(trace)} samples recording; first={trace[0]} last={trace[-1]}")
    r.check("LP-WRAPS", "PT p.801: no wrap while recording (Loop Playback ignored)", len([x for x in w if x[0][2]]) == 0 if rec_on else None,
            f"wraps while recording: {[(a[0], a[3], b[3]) for a, b in w if a[2]]}; all wraps: {[(a[0], a[3], b[3]) for a, b in w]}")
    r.check("LP-STATUS-STOP", "Status line after Stop", None, status_stop)
    r.check("LP-NEWFILES", "New take files", None, json.dumps([(f, next((x['frames'] for x in st['sources'] if x['path'] and f in x['path']), None)) for f in new_files]))
    r.check("LP-NEWCLIPS", "New clips (name, start s, len s, offset, file frames)", None,
            json.dumps([(c["name"], round(c["start"] / SR, 3), round(c["len"] / SR, 3), c["offset"], c["file_frames"]) for c in newc]))
    r.check("LP-OLDCLIPS", "Base-take clips left", None,
            json.dumps([(c["name"], round(c["start"] / SR, 3), round(c["len"] / SR, 3), c["offset"]) for c in oldc]))
    for c in newc:
        tab = pulse_table(r, c)
        r.res.setdefault("pulses", {})[c["name"]] = tab
        r.check("LP-PULSES", f"Pulses in {c['name']} (timeline s, phase ms on 0.3 s grid, amplitude)", None,
                json.dumps([(t[1], t[2], t[3]) for t in tab]))
        beyond = [t for t in tab if t[0] > s(LOOP[1])]
        # LP_EXPECT_LINE=1 (the fix): audio past the loop end is expected, laid out in a line; judged by LP-INLINE.
        expect_line = os.environ.get("LP_EXPECT_LINE") == "1"
        r.check("LP-BEYOND", f"{c['name']}: audio placed past the loop end {LOOP[1]} s", None if (not tab or expect_line) else not beyond,
                f"{len(beyond)} pulses past {LOOP[1]} s; clip ends at {round((c['start'] + c['len']) / SR, 3)} s")
        if tab:
            phases = [t[2] for t in tab]
            amps = [t[3] for t in tab]
            spread = max(phases) - min(phases)
            rising = all(b >= a - 0.002 for a, b in zip(amps, amps[1:]))
            r.check("LP-INLINE", f"{c['name']}: pulses in phase on the 0.3 s grid and source seconds in order (played in a line)",
                    spread <= 2.0 and rising, f"phase spread {round(spread, 1)} ms ({min(phases)}..{max(phases)}); amplitudes non-decreasing: {rising}")
    if newc:
        a, b = newc[0]["start"], newc[-1]["start"] + newc[-1]["len"]
        left = [c for c in oldc if c["start"] + c["len"] <= a + 1]
        right = [c for c in oldc if c["start"] >= b - 1]
        bed_ok = (len(left) == 1 and left[0]["start"] == 0 and left[0]["offset"] == 0 and abs(left[0]["start"] + left[0]["len"] - a) <= 1
                  and len(right) == 1 and right[0]["offset"] == right[0]["start"] and abs(right[0]["start"] - b) <= 1
                  and len(oldc) == 2)
        r.check("LP-BED", "Base take untouched outside the recorded range (same offsets, butted to the new clip)", bed_ok,
                f"new {round(a / SR, 3)}-{round(b / SR, 3)} s; left={[(round(c['start'] / SR, 3), round(c['len'] / SR, 3), c['offset']) for c in left]}; "
                f"right={[(round(c['start'] / SR, 3), round(c['len'] / SR, 3), c['offset']) for c in right]}")
    r.done()


def punch_normal(exe, out):
    punch(exe, out, "punch_normal", None)


def punch_quickpunch(exe, out):
    punch(exe, out, "punch_quickpunch", "options.quickpunch")


def punch_trackpunch(exe, out):
    punch(exe, out, "punch_trackpunch", "options.trackpunch")


def from_stop(exe, out):
    """Record from stop with Loop Playback on, Loop Record off, pre-roll 1 s: N5 says pre-roll once, record 3-5 s, stop."""
    r = rp.Run(exe, out, "from_stop")
    sc = r.sc
    r.setup()
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    sc.ok("options.pre_roll", {"length": s(1.0)}); sc.ok("options.post_roll", {"length": s(1.0)})
    sc.ok("options.pre_post_roll", {"value": True})
    sc.ok("options.loop_playback", {"value": True})
    sc.ok("edit.select", {"tracks": ["Gtr"], "start": s(LOOP[0]), "end": s(LOOP[1])})
    sc.ok("transport.record", {})
    time.sleep(0.3)
    started_by_record = r.transport().get("playing")
    if not started_by_record:
        sc.ok("transport.play", {})
    trace = r.watch(6.0)
    status = sc.status_line()
    sc.ok("transport.stop", {}); time.sleep(2.5)
    st = r.state()
    clips = r.clips("Gtr")
    first = next((x for x in trace if x[1]), None)
    stop = next((x for x in trace if first and x[0] > first[0] and not x[1]), None)
    r.res["trace"] = trace
    r.check("FS-START", "Starts at the pre-roll point 2.0 s", bool(first and abs(first[3] - s(2.0)) < s(0.3)),
            f"started by transport.record alone: {started_by_record}; first playing sample={first}")
    r.check("FS-NOWRAP", "No wrap", not wraps(trace), f"wraps={[(a[0], a[3], b[3]) for a, b in wraps(trace)]}")
    r.check("FS-STOP", "Stops by itself after the post-roll (6.0 s)", bool(stop),
            f"stop sample={stop}; max position={max(x[3] or 0 for x in trace)}; status='{status}'")
    r.check("FS-CLIP", "One clip 3.0-5.0 s", len(clips) == 1 and abs(clips[0]["start"] - s(3.0)) < 64 and abs(clips[0]["len"] - s(2.0)) < 64,
            json.dumps([(c["name"], round(c["start"] / SR, 3), round(c["len"] / SR, 3), c["offset"], c["file_frames"]) for c in clips]))
    r.check("FS-FILES", "Files", None, json.dumps(st["files"]))
    r.done()


SCEN = {"punch_normal": punch_normal, "punch_quickpunch": punch_quickpunch, "punch_trackpunch": punch_trackpunch, "from_stop": from_stop}

if __name__ == "__main__":
    exe, out = os.path.expanduser(sys.argv[1]), os.path.abspath(sys.argv[2])
    for name in sys.argv[3:] or list(SCEN):
        try:
            SCEN[name](exe, out)
        except Exception as e:
            import traceback
            print(f"!! scenario {name} raised: {e}")
            traceback.print_exc()
