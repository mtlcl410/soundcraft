"""Silence gate for asio-auto3 (TEST ONLY): is an armed input that delivers only exact zeros said on the status
line within 2 s, and is an unarmed input of exact zeros never said? Item 6: is a chosen device that goes away
at an automatic reopen kept, said, and reopened when it is back?

usage: python silgate.py <exe> <outdir> <G1|G2|G3|U|D|R>
  G1  no false alarm: a 8 s take on SC_IN only, with pulses. SC_ZERO_IN (In 1 on the Model 12: exact zeros by
      design) is NOT armed. Never "only silence" on the status line; audio.health input.recorded lists SC_IN
      only; input.silent_inputs stays empty.
  G2  positive control: a 6 s take on SC_IN and SC_ZERO_IN. When SC_ZERO_IN's take is exact zeros (truth from
      the take file), the status says "<SC_ZERO_IN> delivers only silence" within 2 s of the press, and after
      Stop "<SC_ZERO_IN> recorded only silence". SC_IN (pulses) is never named.
  G3  the source stops: a 14 s take on SC_IN; the pulse track is muted at 4 s (the harness stops sending
      pulses) and unmuted at 9 s. Truth = the longest run of exact zeros in the take file:
        >= 1.2 s: the status must say "<SC_IN> delivers only silence" within 2 s of the mute, and the text
                  must go within 2 s of the unmute;
        <  0.9 s: the loopback carries a noise floor while muted (not exact zeros): the status must never say
                  silence (no false alarm on a quiet input). Recorded as INFO, then PASS on no false alarm.
  U   hands-on: unplug the interface during a 30 s take (ASIO4ALL keeps calling back with zeros): the status
      says silence within 2 s of the zeros (truth from the take file). Replug; a take records pulses.
  R   fix-1737-rate (RME native): rates 48 -> 96 -> 44.1 -> 48 kHz with a take at each; the input opens first at
      96 kHz (22 inputs, 512 frames only there), no "input parameter invalid", no stale "Cannot record" at 2/5 s.
  L   asio-auto4 item 6b (hands-on): the saved device unplugged before launch: nothing else opens, "is not
      connected" said with where to choose another, opens by itself once plugged in, Record on the first press.
  D   hands-on, item 6 (vendor ASIO, e.g. "ASIO Fireface USB"): unplug while stopped; the status says
      "“<dev>” is disconnected. SoundCraft reopens it when it is back." and no other device opens; replug; the
      status says "is back" and a take records pulses.
Environment: SC_SYSTEM ("ASIO"), SC_DEV ("ASIO4ALL v2"), SC_IN ("In 3"), SC_ZERO_IN ("In 1"), SC_RATE (48000).
Writes <outdir>/log.txt, result.json, app.log."""
import array, json, os, re, struct, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import scen  # noqa: E402
import sclib  # noqa: E402

ZERO_IN = os.environ.get("SC_ZERO_IN", "In 1")
QUIET = re.compile(r"delivers? only silence", re.I)
POLL = 0.1


def floats(path):
    """(rate, channels, array('f')) of a float32 WAV/RF64 take (SoundCraft writes float takes)."""
    b = open(path, "rb").read()
    i, fmt, data = 12, None, None
    while i + 8 <= len(b):
        cid, size = b[i:i + 4], struct.unpack("<I", b[i + 4:i + 8])[0]
        body = i + 8
        if cid == b"fmt ":
            fmt = struct.unpack("<HHIIHH", b[body:body + 16])
        elif cid == b"data":
            size = len(b) - body if size in (0, 0xFFFFFFFF) else size
            data = bytes(b[body:body + size])
        i = body + size + (size & 1)
    _, ch, rate, _, _, bits = fmt
    assert bits == 32, f"{path}: {bits}-bit, expected float32"
    f = array.array("f", data[:len(data) // 4 * 4])
    if sys.byteorder != "little":
        f.byteswap()
    return rate, ch, f


def zero_runs(path):
    """Longest run of exact zeros (+0.0 or -0.0) on channel 0: (seconds, start seconds), and the zero fraction."""
    rate, ch, f = floats(path)
    x = f[::ch]
    best, start, run, at = 0, 0, 0, 0
    zeros = 0
    for i, v in enumerate(x):
        if v == 0.0:
            zeros += 1
            if run == 0:
                at = i
            run += 1
            if run > best:
                best, start = run, at
        else:
            run = 0
    return {"longest_zero_s": round(best / rate, 3), "longest_zero_at_s": round(start / rate, 3),
            "zero_fraction": round(zeros / max(1, len(x)), 6), "seconds": round(len(x) / rate, 3)}


class Gate(scen.Run):
    def setup_tracks(self, inputs, seconds):
        src = os.path.join(self.dir, "pulses.wav")
        scen.wavio.write_pulses(src, scen.SR, seconds, scen.FIRST, scen.PERIOD, scen.AMP)
        self.grid_len = seconds
        self.sc.ok("file.import_audio", {"path": src.replace("\\", "/"), "new_tracks": True, "at": 0})
        self.caps = {}
        for k, inp in enumerate(inputs):
            name = f"cap{k + 1}"
            self.sc.ok("track.new", {"format": "mono", "kind": "audio", "name": name})
            self.sc.ok("track.input", {"tracks": [name], "input": inp})
            self.sc.ok("track.output", {"tracks": [name], "output": "none"})
            self.caps[name] = inp
        self.sc.ok("session.save_as", {"path": self.sess.replace("\\", "/")})
        time.sleep(0.5)
        s = json.load(open(self.sess, encoding="utf-8"))
        self.pulse_track = next(t["name"] for t in s["tracks"] if t["name"] not in self.caps)
        self.say(f"setup: pulses on “{self.pulse_track}”, caps {self.caps}")

    def health_input(self):
        h = self.sc.call("audio.health", {}).get("result") or {}
        return h.get("input") or {}

    def poll_take(self, name, seconds, actions=()):
        """Arm every cap, Record from the start, poll status + health every 0.1 s, run `actions` ((t, label, fn))
        at their times, Stop. Returns the row with the polls, the action times and each cap's take file."""
        sc = self.sc
        sc.ex("mix.record_arm", {"tracks": list(self.caps), "value": True})
        known = {v["id"] for v in json.load(open(self.sess, encoding="utf-8"))["sources"]}
        sc.ex("transport.rtz")
        t0 = time.time()
        reply = sc.ex("transport.record")
        polls, done, marks = [], set(), {}
        while time.time() - t0 < seconds:
            t = time.time() - t0
            for at, label, fn in actions:
                if label not in done and t >= at:
                    marks[label] = round(time.time() - t0, 3)
                    fn()
                    done.add(label)
            inp = self.health_input()
            polls.append({"t": round(time.time() - t0, 2), "status": sc.status(), "silent_inputs": inp.get("silent_inputs"),
                          "recorded": inp.get("recorded"), "callbacks": inp.get("callbacks"), "frames": inp.get("frames"),
                          "signal": inp.get("signal")})
            time.sleep(POLL)
        sc.ex("transport.stop")
        time.sleep(1.0)
        after = sc.status()
        sc.ex("session.save", {})
        time.sleep(0.8)
        s = json.load(open(self.sess, encoding="utf-8"))
        srcs = {v["id"]: v for v in s["sources"]}
        files = {}
        for tr in s["tracks"]:
            if tr["name"] in self.caps:
                clips = [c for pl in tr["playlists"] for c in pl["clips"] if c["content"].get("Audio") and c["content"]["Audio"]["source"] not in known]
                if clips:
                    path = os.path.join(os.path.dirname(self.sess), srcs[clips[0]["content"]["Audio"]["source"]]["path"])
                    files[self.caps[tr["name"]]] = {"file": os.path.basename(path), **zero_runs(path)}
        sc.ex("mix.record_arm", {"tracks": list(self.caps), "value": False})
        row = {"take": name, "record_reply": reply, "marks": marks, "status_after_stop": after, "files": files,
               "statuses": [(p["t"], p["status"]) for i, p in enumerate(polls) if i == 0 or p["status"] != polls[i - 1]["status"]],
               "silent_inputs": [(p["t"], p["silent_inputs"]) for i, p in enumerate(polls) if i == 0 or p["silent_inputs"] != polls[i - 1]["silent_inputs"]],
               "recorded_first": polls[0]["recorded"] if polls else None, "recorded_last": polls[-1]["recorded"] if polls else None,
               "input_callbacks": (polls[0]["callbacks"], polls[-1]["callbacks"]) if polls else None,
               "input_frames": (polls[0]["frames"], polls[-1]["frames"]) if polls else None,
               "log": [l[-240:] for l in self.new_log()]}
        row["_polls"] = polls
        self.res["takes"].append({k: v for k, v in row.items() if k != "_polls"})
        self.say(f"TAKE {name}: {json.dumps({k: v for k, v in row.items() if k != '_polls'}, default=str)}")
        return row


def said_at(row, inp, after=0.0):
    """When the status first named `inp` as delivering only silence, at or after `after` (s from the press)."""
    return next((t for t, s in row["statuses"] if t >= after and QUIET.search(s or "") and re.search(rf"\b{re.escape(inp)}\b", s or "")), None)


def any_quiet(row):
    return [(t, s) for t, s in row["statuses"] if QUIET.search(s or "")]


def g1(r):
    r.setup_tracks([scen.INP], 12)
    row = r.poll_take("G1", 8.0)
    r.check("G1/no-false-alarm", "intuitive", not any_quiet(row) and not re.search("only silence", row["status_after_stop"] or ""),
            f"statuses {row['statuses']}; after stop {row['status_after_stop']!r}")
    names = [x.get("input") for x in (row["recorded_last"] or [])]
    r.check("G1/recorded-inputs", "data", names == [scen.INP], f"audio.health input.recorded {row['recorded_last']} (expect only {scen.INP}; never {ZERO_IN})")
    r.check("G1/silent-inputs", "data", all(not s for _, s in row["silent_inputs"]), f"silent_inputs over the take {row['silent_inputs']}")
    f = row["files"].get(scen.INP) or {}
    r.check("G1/take", "data", None, f"{scen.INP} take: {f}")


def g2(r):
    r.setup_tracks([scen.INP, ZERO_IN], 10)
    row = r.poll_take("G2", 6.0)
    z = row["files"].get(ZERO_IN) or {}
    if not z or z.get("zero_fraction", 0) < 0.999:
        r.check("G2/control", "data", None, f"{ZERO_IN} is not exact zeros on this device ({z}): no positive control here")
    else:
        t = said_at(row, ZERO_IN)
        r.check("G2/said-within-2s", "intuitive", t is not None and t <= 2.0, f"{ZERO_IN} said at {t} s after the press; statuses {row['statuses']}")
        r.check("G2/take-named", "intuitive", bool(re.search(rf"{re.escape(ZERO_IN)}\b[^.]*recorded only silence", row["status_after_stop"] or "")),
                f"after stop {row['status_after_stop']!r}")
    r.check("G2/signal-input-not-named", "intuitive", said_at(row, scen.INP) is None and scen.INP + " recorded only" not in (row["status_after_stop"] or ""),
            f"{scen.INP} (pulses) never named; statuses {row['statuses']}")


def g3(r):
    r.setup_tracks([scen.INP], 18)
    mute = lambda v: r.sc.ex("mix.mute", {"tracks": [r.pulse_track], "value": v})  # noqa: E731
    row = r.poll_take("G3", 14.0, actions=((4.0, "mute", lambda: mute(True)), (9.0, "unmute", lambda: mute(False))))
    f = row["files"].get(scen.INP) or {}
    m, u = row["marks"].get("mute"), row["marks"].get("unmute")
    run = f.get("longest_zero_s") or 0
    if run >= 1.2:
        t = said_at(row, scen.INP, after=m or 0)
        r.check("G3/said-within-2s", "intuitive", t is not None and t - m <= 2.0, f"exact zeros for {run} s from {f.get('longest_zero_at_s')} s; said {None if t is None else round(t - m, 2)} s after the mute")
        gone = next((tt for tt, s in row["statuses"] if tt >= (u or 0) and not QUIET.search(s or "")), None)
        r.check("G3/cleared-within-2s", "intuitive", gone is not None and gone - u <= 2.0, f"status without silence {None if gone is None else round(gone - u, 2)} s after the unmute")
    elif run < 0.9:
        r.check("G3/floor", "data", None, f"muted, the loopback carried a floor (longest exact-zero run {run} s): not exact zeros, by design not said")
        r.check("G3/no-false-alarm", "intuitive", not any_quiet(row), f"statuses {row['statuses']}")
    else:
        r.check("G3/borderline", "data", None, f"longest exact-zero run {run} s (0.9–1.2 s): not judged; statuses {row['statuses']}")
    r.check("G3/take", "data", None, f"take {f}; silent_inputs {row['silent_inputs']}")


def u(r):
    """asio-auto4: unplug while recording. The status must say the recording stopped and the take is kept, and
    that SoundCraft reopens the device when it is back (no Reconnect); after the replug "is back" comes by itself
    and Record works on the first press (track "cap1")."""
    r.setup_tracks([scen.INP], 34)
    input("\n>>> Press Enter to start a 30 s take, then UNPLUG the interface's USB about 5 s into it: ")
    row = r.poll_take("U", 30.0)
    f = row["files"].get(scen.INP) or {}
    run = f.get("longest_zero_s") or 0
    t = said_at(row, scen.INP, after=f.get("longest_zero_at_s") or 0)
    r.check("U/zeros-said-within-2s", "intuitive", run < 1.2 or (t is not None and t - f["longest_zero_at_s"] <= 2.0 + 0.3),
            f"exact zeros {run} s from {f.get('longest_zero_at_s')} s (take time); said at {t} s; statuses {row['statuses']}")
    stop = next(((tt, st) for tt, st in row["statuses"] if re.search(r"Recording stopped", st or "")), None)
    r.check("U/stop-said", "intuitive", stop is not None and "The take is kept up to there" in stop[1] and "when it is back" in stop[1]
            and "Reconnect" not in stop[1], f"stop status {stop!r} (expect 'Recording stopped: … The take is kept up to there. "
            f"SoundCraft reopens it when it is back.', no Reconnect)")
    r.check("U/take-kept", "data", bool(f), f"take file {f}")
    st = r.sc.status()
    r.check("U/waiting", "data", None, f"status after the take window: {st!r}")
    input("\n>>> Plug the interface back in now, then press Enter at once (do NOT press Reconnect): ")
    t1 = time.time()
    back, seen = None, []
    while time.time() - t1 < 40 and back is None:
        st = r.sc.status()
        if not seen or seen[-1][1] != st:
            seen.append((round(time.time() - t1, 2), st))
        if "is back" in (st or ""):
            back = round(time.time() - t1, 2)
        time.sleep(0.25)
    r.check("U/back", "intuitive", back is not None, f"“is back” after {back} s (needs <= 40 s; ASIO4ALL retries every 2/4/8 s); statuses {seen}")
    r.say("   log:", [l[-220:] for l in r.new_log()][:30])
    time.sleep(1.0)
    r.judge_take(r.take("U-take", 6.0, track="cap1"))


def rates(r):
    """fix-1737-rate (RME native ASIO, UFX): 48 -> 96 -> 44.1 -> 48 kHz with a take at each. Before the input opens
    first at a new rate the driver is set to it and the device listed again, so at 96 kHz the input opens first with
    the driver's 22 inputs and 512 frames (never "input parameter invalid"), and back at 48 kHz with 30. The status
    must not say "Cannot record" / "No audio input" at 2 s or 5 s."""
    r.setup(monitor=False, seconds=12)
    for rate in (48_000, 96_000, 44_100, 48_000):
        label = f"R{rate}"
        if any(e["event"] == label for e in r.res["events"]):
            label += "b"
        n0 = len(sclib.log_lines(r.dir))
        t0 = time.time()
        rep = r.apply(sample_rate=rate)
        ev = r.watch(label, t0, 5.0, rep)
        r.judge_event(ev)
        lines = sclib.log_lines(r.dir)[n0:]
        for m in ("2.0", "5.0"):
            st = ev["status_marks"].get(m, {}).get("status") or ""
            r.check(f"{label}/no-cannot-record-{m}s", "intuitive", "Cannot record" not in st and "No audio input" not in st, f"status at {m} s {st!r}")
        bad = [l[-220:] for l in lines if "input parameter invalid" in l or "audio input not opened" in l]
        r.check(f"{label}/no-invalid-parameter", "data", not bad, f"log {bad}")
        r.say("   log:", [l[-220:] for l in lines if re.search(r"audio driver set|audio device:|runs at|audio devices opened|cannot open", l)][:12])
        ring = r.health_input()
        r.check(f"{label}/device", "data", None,
                f"rate {ev['end']['rate']}, buffer {ev['end']['buffer']}, running {ev['end']['buffer_running']}, input channels {ring.get('channels')}")
        r.judge_take(r.take(f"{label}-take", 6.0))


def launch_missing(r):
    """asio-auto4 item 6b (H5): the saved device was unplugged BEFORE this launch. Nothing else opens (no
    "using the default", no "audio devices opened" naming another device); the status says it is not connected
    and where to choose another; once plugged in it opens by itself; Record works on the first press."""
    dev = scen.DEV
    t0 = r.t_launch + r.port_s
    polls = []
    while time.time() - t0 < 6:
        s = r.snap()
        polls.append((round(s["t"] - t0, 1), s["status"], s["device"], s["silent"]))
        time.sleep(0.25)
    lines = r.new_log()
    others = [l for l in lines if "audio devices opened" in l and dev not in l]
    said = next((t for t, st, _, _ in polls if "is not connected" in (st or "")), None)
    r.check("L/said", "intuitive", said is not None and all("Setup" in (st or "") for t, st, _, _ in polls if "is not connected" in (st or "")),
            f"“is not connected … choose it in Setup › Playback Engine” at {said} s; statuses {sorted(set(p[1] for p in polls))[:6]}")
    r.check("L/no-other-device", "intuitive", not others and not any("using the default" in l for l in lines),
            f"other opens {others}; log {[l[-200:] for l in lines][:12]}")
    r.check("L/choice-kept", "data", None, f"ui.audio_device: {json.dumps(r.sc.ex('ui.audio_device', {}), default=str)[:400]}")
    r.setup(monitor=False, seconds=12)
    input(f"\n>>> Plug “{dev}” back in now, then press Enter at once (do NOT press Reconnect): ")
    t1 = time.time()
    back = None
    while time.time() - t1 < 30 and back is None:
        if "is back" in (r.sc.status() or ""):
            back = round(time.time() - t1, 2)
        time.sleep(0.25)
    r.check("L/back", "intuitive", back is not None, f"“is back” after {back} s")
    time.sleep(1.0)
    r.judge_take(r.take("L-take", 6.0))


def d(r):
    r.setup(monitor=False, seconds=12)
    dev = scen.DEV
    input(f"\n>>> Transport stopped. UNPLUG “{dev}” now, then press Enter: ")
    t0 = time.time()
    polls = []
    while time.time() - t0 < 30:
        s = r.snap()
        polls.append((round(s["t"] - t0, 1), s["status"], s["device"], s["silent"]))
        time.sleep(0.25)
    away = next((t for t, st, _, _ in polls if "is disconnected" in (st or "")), None)
    lines = r.new_log()
    others = [l for l in lines if "audio devices opened" in l and dev not in l and "No audio device" not in l]
    r.check("D/said", "intuitive", away is not None, f"“is disconnected” at {away} s; statuses {sorted(set(p[1] for p in polls))[:6]}")
    r.check("D/no-other-device", "intuitive", not others and not any("using the default" in l for l in lines),
            f"other opens {others}; log {[l[-200:] for l in lines][:12]}")
    cfg = r.sc.ex("ui.audio_device", {})
    r.check("D/choice-kept", "data", None, f"ui.audio_device while away: {json.dumps(cfg, default=str)[:400]}")
    input(f"\n>>> Plug “{dev}” back in now, then press Enter at once: ")
    t1 = time.time()
    back = None
    while time.time() - t1 < 30 and back is None:
        st = r.sc.status()
        if "is back" in st:
            back = round(time.time() - t1, 2)
        time.sleep(0.25)
    r.check("D/back", "intuitive", back is not None, f"“is back” after {back} s (the device may need a few seconds to come up)")
    time.sleep(1.0)
    r.judge_take(r.take("D-take", 6.0))


if __name__ == "__main__":
    exe, out, name = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3]
    if name == "L":
        input(f"\n>>> UNPLUG “{scen.DEV}” now (SoundCraft is not running yet), then press Enter to launch it: ")
    run = Gate(exe, out, name, buf=256)
    try:
        {"G1": g1, "G2": g2, "G3": g3, "U": u, "D": d, "R": rates, "L": launch_missing}[name](run)
    except Exception as e:  # noqa: BLE001
        import traceback
        run.check("harness", "data", False, f"HARNESS ERROR: {e!r}")
        run.say(traceback.format_exc())
    finally:
        run.close()
