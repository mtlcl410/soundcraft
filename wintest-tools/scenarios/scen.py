"""ASIO4ALL scenario runner (TEST ONLY): can a user use SoundCraft on ASIO4ALL with no manual step?

usage: python scen.py <exe> <outdir> <scenario> [args]
  S0              first run: fresh config, no saved settings; one Apply of ASIO4ALL in/out (48k/256), arm a
                  track on SC_IN, press Record once (2 s take)
  S1 <buffer>     launch with ASIO4ALL saved at <buffer>: input live within 3 s; one monitored 6 s take
                  (placement on the pulse grid, monitor round trip vs reported in + out)
  S2              saved at 256, monitoring: a take; three identical Applies 2.5 s apart; a take
  S3              saved at 48k/256, monitoring: a take; Apply 44.1k, a take; when SoundCraft went back to 48k on its
                  own, Apply 44.1k again (the user insists), a take; Apply 48k, a take. Plus the silence checks:
                  an input of exact zeros is said on the status line within 2 s (silence + a rate), an input that
                  works never is, and Record never reports a silent take as a plain success
  S3x <rate>      launch saved at <rate>/256 (a rate with no earlier signal in this run), monitoring: the
                  same silence checks at launch, then a take
  S4              saved at 256, monitoring: a take; Apply 64, a take; 1024, a take; 256, a take
  S5              saved at 256, monitoring: a take; Playback Engine "Reconnect audio device" clicked (OCR on
                  the app's own screenshot, then ui.click), a take; again, a take
  S6 [min] [rec]  saved at 256: <min> (20) minutes of monitoring with a 6 s take every minute, then one
                  continuous <rec> (10) minute take
  S7 [sec]        saved at 256: a take; then CPU stress (cpu_count - 1 busy workers) during one <sec> (120)
                  second monitored take
Environment: SC_SYSTEM ("ASIO"), SC_DEV ("ASIO4ALL v2"), SC_IN ("In 3"), SC_RATE (48000).

Signal: a pulse train on its own track to Main (-20 dBFS one-sample pulses, every 0.5 s from 0.25 s), so
the loopback carries it to SC_IN. Track "monitor" on SC_IN at -20 dB with input monitoring on (not in S0);
track "cap" records SC_IN. In a take, each pulse gives the placement error (timeline position - grid) and,
with monitoring, its echo gives the monitor round trip (echo - pulse).

Judged from data only:
  input live     = ui.audio_device latency.input.samples is a number (heads without a latency report:
                   unknown, judged by the next take)
  take           = every grid pulse inside the clip found; placement spread <= 2 samples
  round trip     = every trip within one running buffer of reported input + output latency
  resets         = app log lines with ms after the event
Silence (asio-auto2, every scenario): an input that delivers only exact zeros (audio.health input.signal
"silent", or the app's "audio input silent" log line) must be said on the status line within 2 s of the event,
with a rate to try; an input that is not silent must never be said to be; a take of (nearly) all exact zeros
with no pulses must be said to be silent on the status line after Stop (no plain "Recorded N clip(s)").
Intuitive use (judged alongside): no manual step ever (this harness never sends Reconnect, a second Apply
or a restart; S5's clicks are the scenario); the status line tells the truth within 2 s (when the data says
the input works, the status at 2 s and 5 s must not say unavailable / Reconnect / Cannot record); Record
works on the first press after every event.
NO manual Reconnect is ever sent as a recovery.
Writes <outdir>/log.txt, result.json, app.log."""
import json, os, re, statistics, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import sclib  # noqa: E402
import wavio  # noqa: E402

SYSTEM = os.environ.get("SC_SYSTEM", "ASIO")
DEV = os.environ.get("SC_DEV", "ASIO4ALL v2")
INP = os.environ.get("SC_IN", "In 3")
SR = int(os.environ.get("SC_RATE", "48000"))
AMP = 0.1               # -20 dBFS pulses
FIRST, PERIOD = 0.25, 0.5
MON_DB = -20
EVENT = re.compile(r"(audio devices opened|audio device reset|input stream error|audio stream error|is not available|"
                   r"audio input not opened|Reopened idle ASIO|Cannot yet reopen|monitor input was|panicked| ERROR |"
                   r"audio input silent|audio input signal|the audio take is silent|TEST ONLY)")
SILENCE = re.compile(r"silen", re.I)           # "delivers only silence", "the audio is silent"
RATE_HINT = re.compile(r"\d(\.\d+)? ?k?Hz")
RESET = re.compile(r"reset was requested|resynchronization was requested|sample rate changed|stream error", re.I)
BAD_STATUS = re.compile(r"unavailable|reconnect|cannot record|no audio input|not available|stopped providing|"
                        r"reopens it in a moment", re.I)
MARKS = (0.5, 2.0, 5.0)


def med(xs):
    return statistics.median(xs) if xs else None


class Run:
    def __init__(self, exe, out, name, buf=None, rate=None):
        self.dir = out
        os.makedirs(out, exist_ok=True)
        self.say = sclib.Log(os.path.join(out, "log.txt"))
        self.cfg = {"system": SYSTEM, "output": DEV, "input": DEV, "sample_rate": rate or SR, "buffer_size": buf or 256}
        pre = dict(self.cfg) if buf else None
        self.t_launch = time.time()
        self.proc, port, self.port_s = sclib.launch(exe, out, pre)
        self.sc = sclib.SC(port)
        self.res = {"scenario": name, "system": SYSTEM, "device": DEV, "input": INP, "saved_config": pre,
                    "control_port_s": round(self.port_s, 2), "events": [], "takes": [], "checks": []}
        self.seen = 0
        self.sess = os.path.join(out, "s.scraft")
        self.monitor = False
        self.burners = []

    # --- checks ---------------------------------------------------------------------------------
    def check(self, cid, kind, ok, detail):
        """kind: 'data' or 'intuitive'. ok: True / False / None (INFO)."""
        self.res["checks"].append({"id": cid, "kind": kind, "ok": ok, "detail": detail})
        self.say(f"[{'PASS' if ok else 'FAIL' if ok is False else 'INFO'}] {kind:9s} {cid}: {detail}")

    # --- device ---------------------------------------------------------------------------------
    def apply(self, **kw):
        self.cfg.update(kw)
        return self.sc.ex("ui.audio_device", dict(self.cfg))

    def snap(self):
        d = self.sc.ex("ui.audio_device", {})
        h = self.sc.call("audio.health", {}).get("result") or {}
        lat = d.get("latency") if isinstance(d, dict) else None
        dev = (d.get("device") or {}) if isinstance(d, dict) else {}
        inl = ((lat or {}).get("input") or {}).get("samples") if lat is not None else None
        outl = ((lat or {}).get("output") or {}).get("samples") if lat is not None else None
        hh = h.get("health") or {}
        return {"t": time.time(), "has_latency": lat is not None, "input_latency": inl, "output_latency": outl,
                "live": (isinstance(inl, (int, float)) and not dev.get("silent")) if lat is not None else None,
                "device": dev.get("name"), "rate": dev.get("sample_rate"), "buffer": dev.get("buffer_size"),
                "buffer_running": dev.get("buffer_running") or dev.get("buffer_size"), "silent": dev.get("silent"),
                "callbacks": hh.get("callbacks"), "xruns": hh.get("xruns"), "late": hh.get("late_callbacks"),
                "ring": h.get("input"), "signal": (h.get("input") or {}).get("signal"), "status": self.sc.status()}

    def new_log(self):
        lines = sclib.log_lines(self.dir)
        new = [l for l in lines[self.seen:] if EVENT.search(l)]
        self.seen = len(lines)
        return new

    def watch(self, name, t0, secs=5.0, reply=None):
        """Poll for `secs` after an event at t0: input live (time to live), status at 0.5/2/5 s, log lines."""
        polls = []
        while time.time() - t0 < secs:
            polls.append(self.snap())
            time.sleep(0.1)
        polls.append(self.snap())
        lines = self.new_log()
        marks = {}
        for m in MARKS:
            p = next((p for p in polls if p["t"] - t0 >= m), polls[-1])
            marks[str(m)] = {"status": p["status"], "live": p["live"], "signal": p["signal"], "rate": p["rate"]}
        live_at = next((round(p["t"] - t0, 2) for p in polls if p["live"]), None)
        resets = [{"ms": None if sclib.stamp(l) is None else round((sclib.stamp(l) - t0) * 1000), "line": l[-220:]}
                  for l in lines if "stream error" in l and RESET.search(l)]
        opens = [None if sclib.stamp(l) is None else round((sclib.stamp(l) - t0) * 1000) for l in lines if "audio devices opened" in l]
        ev = {"event": name, "has_latency": any(p["has_latency"] for p in polls), "reply_device": (reply or {}).get("device") if isinstance(reply, dict) else None,
              "reply_error": (reply or {}).get("_error") if isinstance(reply, dict) else None,
              "live_end": polls[-1]["live"], "live_after_s": live_at, "status_marks": marks, "resets": resets,
              "opens_ms": opens, "auto_reopen": sum("reopening the devices" in l for l in lines),
              "left_to_user": sum("left to the user" in l for l in lines),
              "signals": [(round(p["t"] - t0, 1), p["signal"], p["rate"]) for i, p in enumerate(polls) if i == 0 or (p["signal"], p["rate"]) != (polls[i - 1]["signal"], polls[i - 1]["rate"])],
              "silent_said": next((round(p["t"] - t0, 2) for p in polls if SILENCE.search(p["status"] or "")), None),
              "silent_seen": any(p["signal"] == "silent" for p in polls) or any("audio input silent: “" in l for l in lines),
              "fell_back": sum("going back to" in l for l in lines),
              "end": {k: polls[-1][k] for k in (
                  "input_latency", "output_latency", "rate", "buffer", "buffer_running", "silent", "callbacks", "xruns", "late", "ring")},
              "log": [l[-240:] for l in lines]}
        self.res["events"].append(ev)
        self.say(f"   signal (t s, signal, rate): {ev['signals']}; silence said after {ev['silent_said']} s; fell back {ev['fell_back']}")
        self.say(f"EVENT {name}: live at end {ev['live_end']} (first live after {live_at} s); resets {[(r['ms']) for r in resets]} ms; "
                 f"opens {opens} ms; auto-reopen {ev['auto_reopen']}; left to user {ev['left_to_user']}; end {ev['end']}")
        for m, v in marks.items():
            self.say(f"   status at {m} s (live {v['live']}): {v['status']!r}")
        for l in lines:
            self.say("   log:", l[-240:])
        return ev

    def judge_event(self, ev, deadline=3.0):
        """Data: the input is live within `deadline` s (unknown on heads without a latency report).
        Intuitive: when the input works, the status at 2 s and 5 s does not say it is broken."""
        name = ev["event"]
        if not ev["has_latency"]:
            self.check(f"{name}/input-live", "data", None, "this head reports no input latency: judged by the next take")
        else:
            ok = ev["live_after_s"] is not None and ev["live_after_s"] <= deadline and bool(ev["live_end"])
            self.check(f"{name}/input-live", "data", ok, f"first live after {ev['live_after_s']} s (need <= {deadline}), live at end {ev['live_end']}; "
                       f"resets at {[r['ms'] for r in ev['resets']]} ms, opens at {ev['opens_ms']} ms, auto-reopen {ev['auto_reopen']}, left to user {ev['left_to_user']}")
        stale = [f"{m} s: {v['status']!r}" for m, v in ev["status_marks"].items() if m != "0.5" and v["live"] and BAD_STATUS.search(v["status"] or "")]
        if any(v["live"] for v in ev["status_marks"].values()) or ev["live_end"]:
            self.check(f"{name}/status-truthful", "intuitive", not stale, "stale error text while the input works: " + "; ".join(stale) if stale else
                       f"no error text at 2/5 s while the input works ({ev['status_marks']['2.0']['status']!r})")
        else:
            self.check(f"{name}/status-truthful", "intuitive", None, f"input not live: status at 5 s {ev['status_marks']['5.0']['status']!r}")
        if ev["left_to_user"]:
            self.check(f"{name}/no-manual-step", "intuitive", False, f"{ev['left_to_user']} reset(s) left to the user: a Reconnect would be needed")
        judge_silence_event(self, ev)

    # --- session --------------------------------------------------------------------------------
    def setup(self, monitor=True, seconds=12):
        src = os.path.join(self.dir, "pulses.wav")
        n = wavio.write_pulses(src, SR, seconds, FIRST, PERIOD, AMP)
        self.grid_len = seconds
        self.sc.ok("file.import_audio", {"path": src.replace("\\", "/"), "new_tracks": True, "at": 0})
        if monitor:
            self.sc.ok("track.new", {"format": "mono", "kind": "audio", "name": "monitor"})
            self.sc.ok("track.input", {"tracks": ["monitor"], "input": INP})
            self.sc.ok("mix.volume", {"tracks": ["monitor"], "db": MON_DB})
            self.sc.ok("mix.input_monitor", {"tracks": ["monitor"], "value": True})
            self.monitor = True
        self.sc.ok("track.new", {"format": "mono", "kind": "audio", "name": "cap"})
        self.sc.ok("track.input", {"tracks": ["cap"], "input": INP})
        self.sc.ok("track.output", {"tracks": ["cap"], "output": "none"})
        self.sc.ok("session.save_as", {"path": self.sess.replace("\\", "/")})
        time.sleep(0.5)
        self.say(f"setup: {n} pulses over {seconds} s, monitor {monitor}")

    def take(self, name, seconds, stress=0, track="cap"):
        """Arm `track`, Record from the start (first press), stop, read the take. Returns the take row."""
        sc = self.sc
        before = self.snap()
        sc.ex("mix.record_arm", {"tracks": [track], "value": True})
        s0 = json.load(open(self.sess, encoding="utf-8"))
        known = {v["id"] for v in s0["sources"]}
        workers = []
        if stress:
            workers = [subprocess.Popen([sys.executable, os.path.join(HERE, "stress.py"), "worker"]) for _ in range(stress)]
            time.sleep(2.0)
        sc.ex("transport.rtz")
        r = sc.ex("transport.record")
        time.sleep(0.5)
        st_press = sc.status()
        tr_press = sc.ex("transport.status")
        mid = []
        t_end = time.time() + seconds - 0.5
        while time.time() < t_end:
            time.sleep(min(60.0, max(0.0, t_end - time.time())))
            if time.time() < t_end - 1:
                mid.append(self.snap())
        sc.ex("transport.stop")
        time.sleep(1.0)
        st_stop = sc.status()
        time.sleep(1.5 + seconds / 120)
        for w in workers:
            w.kill()
        after = self.snap()
        sc.ex("session.save", {})
        time.sleep(0.5 + seconds / 300)
        s = json.load(open(self.sess, encoding="utf-8"))
        srcs = {v["id"]: v for v in s["sources"]}
        tr = next(t for t in s["tracks"] if t["name"] == track)
        clips = [c for pl in tr["playlists"] for c in pl["clips"] if c["content"].get("Audio") and c["content"]["Audio"]["source"] not in known]
        # Reported latencies are in device frames; takes are at the session rate (SR).
        conv = lambda s_: None if s_["input_latency"] is None else round(((s_["input_latency"] or 0) + (s_["output_latency"] or 0)) * SR / (s_["rate"] or SR))  # noqa: E731
        rep, rep_after = conv(before), conv(after)
        row = {"take": name, "seconds": seconds, "stress_workers": stress, "record_reply": r, "status_at_press": st_press,
               "status_after_stop": st_stop, "signal_before": before["signal"], "signal_after": after["signal"],
               "recording_at_press": (tr_press or {}).get("recording"), "clips": len(clips), "reported_rt": rep, "reported_rt_after": rep_after,
               "buffer_running": None if not before["buffer_running"] else round(before["buffer_running"] * SR / (before["rate"] or SR)),
               "buffer_device_frames": before["buffer_running"], "rate": before["rate"], "monitor": self.monitor,
               "xruns": None if after["xruns"] is None or before["xruns"] is None else after["xruns"] - before["xruns"],
               "late": None if after["late"] is None or before["late"] is None else after["late"] - before["late"],
               "callbacks": None if after["callbacks"] is None or before["callbacks"] is None else after["callbacks"] - before["callbacks"],
               "ring_after": after["ring"], "mid_samples": [{k: m[k] for k in ("input_latency", "output_latency", "xruns", "late", "ring")} for m in mid]}
        if clips:
            c = clips[0]
            a = c["content"]["Audio"]
            path = os.path.join(os.path.dirname(self.sess), srcs[a["source"]]["path"])
            rate, x = wavio.read_ch0(path)
            grid, k = [], 0
            while FIRST + k * PERIOD < self.grid_len:
                g = int(round((FIRST + k * PERIOD) * SR))
                if c["start"] + 0.03 * SR <= g < c["start"] + c["length"] - 0.03 * SR:
                    grid.append(g)
                k += 1
            an = wavio.analyse(x, rate, c["start"], a["offset"], c["length"], grid, mon_gain=10 ** (MON_DB / 20))
            an["zero_fraction"] = round(sum(1 for v in x if v == 0) / max(1, len(x)), 6)
            row.update({"take_rate": rate, "clip_start": c["start"], "clip_len_s": round(c["length"] / rate, 3), "file": os.path.basename(path), **an})
            if an["errors"]:
                row["placement"] = {"median": med(an["errors"]), "spread": max(an["errors"]) - min(an["errors"])}
            if an["trips"] and rep is not None:
                row["added"] = sorted(set(t - rep for t in an["trips"]))
        self.res["takes"].append(row)
        self.say(f"TAKE {name}: {json.dumps({k: v for k, v in row.items() if k not in ('errors', 'trips', 'echo_ratio', 'mid_samples', 'record_reply')}, default=str)}")
        if row.get("errors"):
            self.say(f"   errors (first 20): {row['errors'][:20]}  trips (first 20): {row.get('trips', [])[:20]}")
        return row

    def judge_take(self, row, base=None, strict_unchanged=False):
        """Data: every pulse, consistent placement, xruns; round trip vs reported (and vs a base take).
        Intuitive: Record worked on the first press."""
        n = row["take"]
        judge_silent_take(self, row)
        dead = row["clips"] and not row.get("found") and (row.get("zero_fraction") or 0) > 0.99
        if dead and SILENCE.search(row.get("status_after_stop") or "") and SILENCE.search(row.get("status_at_press") or ""):
            # The input delivers only silence and SoundCraft said so at the press and after Stop: the take is
            # truthfully silent. A user still has to change the rate or the interface: recorded, not a harness FAIL.
            self.check(f"{n}/silent-input", "intuitive", None, "the input delivers only exact zeros; said at the press and after Stop; "
                       f"a user must set the interface or choose another rate (status at press {row['status_at_press'][:160]!r})")
            return
        press_ok = bool(row["recording_at_press"]) and not re.search(r"cannot record", row["status_at_press"] or "", re.I) and row["clips"] >= 1
        self.check(f"{n}/record-first-press", "intuitive", press_ok and row.get("found", 0) > 0,
                   f"recording {row['recording_at_press']}, status {row['status_at_press']!r}, clips {row['clips']}, pulses {row.get('found', 0)}")
        if not row["clips"]:
            self.check(f"{n}/take", "data", False, "no clip")
            return
        spread = (row.get("placement") or {}).get("spread")
        ok = row["found"] == row["expected"] and row["expected"] > 0 and spread is not None and spread <= 2
        self.check(f"{n}/take", "data", ok, f"{row['found']}/{row['expected']} pulses (missing {row['missing'][:10]}), placement median "
                   f"{(row.get('placement') or {}).get('median')} spread {spread} samples, take rate {row.get('take_rate')}, peak {row.get('peak_dbfs')} dBFS")
        if row["xruns"] is not None:
            self.check(f"{n}/xruns", "data", row["xruns"] == 0, f"xruns {row['xruns']}, late callbacks {row['late']} (info), callbacks {row['callbacks']}")
        if not row["monitor"]:
            return
        trips, rep, buf = row.get("trips") or [], row["reported_rt"], row["buffer_running"] or 0
        if not trips:
            self.check(f"{n}/round-trip", "data", False, "no monitor echo found")
            return
        if rep is None:
            self.check(f"{n}/round-trip", "data", None, f"trips {sorted(set(trips))[:8]} (this head reports no latency)")
        else:
            bad = [t for t in trips if abs(t - rep) > buf]
            self.check(f"{n}/round-trip", "data", not bad and len(trips) >= row["found"] - 1,
                       f"reported {rep}, buffer {buf}; trips {len(trips)} of {row['found']} values {sorted(set(trips))[:8]}; added {row.get('added', [])[:8]}")
        if base and base.get("trips"):
            b = med(base["trips"])
            tol = 2 if strict_unchanged else buf
            grow = [t for t in trips if t - b > tol]
            self.check(f"{n}/vs-base", "data", not grow, f"base median {b}; max {max(trips)}; {len(grow)} trips above base + {tol}")

    def close(self):
        self.res["final_log"] = self.new_log()
        lines = sclib.log_lines(self.dir)
        self.res["warn_error"] = [l[-240:] for l in lines if " WARN " in l or " ERROR " in l or "panicked" in l][:60]
        data = [c for c in self.res["checks"] if c["kind"] == "data"]
        intu = [c for c in self.res["checks"] if c["kind"] == "intuitive"]
        self.res["verdict"] = {
            "data": "PASS" if data and all(c["ok"] is not False for c in data) else "FAIL",
            "intuitive": "PASS" if all(c["ok"] is not False for c in intu) else "FAIL",
            "intervene_where": [c["id"] + ": " + c["detail"][:120] for c in self.res["checks"] if c["ok"] is False and (
                c["kind"] == "intuitive" or c["id"].endswith("input-live"))],
        }
        self.say("VERDICT", json.dumps(self.res["verdict"]))
        json.dump(self.res, open(os.path.join(self.dir, "result.json"), "w", encoding="utf-8"), indent=1, default=str)
        sclib.stop(self.proc, self.sc)


# --- scenarios ---------------------------------------------------------------------------------------------
def s0(r):
    """First run: no saved settings, one Apply, arm, Record."""
    first = r.snap()
    r.say("at launch (default device):", json.dumps({k: first[k] for k in ("device", "rate", "buffer", "status")}))
    r.setup(monitor=False, seconds=12)
    t0 = time.time()
    rep = r.apply()
    r.judge_event(r.watch("S0-apply", t0, 5.0, rep))
    r.judge_take(r.take("S0-take", 2.0))


def s1(r):
    """Launch with the device saved: live within 3 s of the control port (a user waits for the window)."""
    t0 = r.t_launch + r.port_s
    r.judge_event(r.watch("S1-launch", t0, 5.0))
    r.setup(monitor=True, seconds=12)
    time.sleep(1.0)
    r.judge_take(r.take("S1-take", 6.0))


def with_base(r, seconds=12):
    t0 = r.t_launch + r.port_s
    r.judge_event(r.watch("launch", t0, 5.0))
    r.setup(monitor=True, seconds=seconds)
    time.sleep(1.0)
    base = r.take("base", 6.0)
    r.judge_take(base)
    return base


def s2(r):
    base = with_base(r)
    evs = []
    for i in range(3):
        t0 = time.time()
        rep = r.apply()
        evs.append(r.watch(f"S2-apply{i + 1}", t0, 2.5 if i < 2 else 5.0, rep))
    for ev in evs:
        r.judge_event(ev, deadline=2.5 if ev is not evs[-1] else 3.0)
    r.judge_take(r.take("S2-after", 6.0), base)
    time.sleep(12)  # past the 10 s guard: the round trip must still be the same
    r.judge_take(r.take("S2-after-12s", 6.0), base)


def judge_silence_event(r, ev):
    """Intuitive: an input that delivers only exact zeros is said on the status line within 2 s of the event
    (silence and a rate to try); an input that delivers a signal is never said to be silent."""
    name = ev["event"]
    marks = ev["status_marks"]
    if ev["silent_seen"]:
        said = ev["silent_said"]
        # Within 2 s of the event, or of the (re)open the input started on: on Core Audio a rate change alone
        # takes about 2 s before any input runs; on ASIO4ALL the reopen is about 0.1-0.2 s after the event.
        opens = [o / 1000 for o in ev["opens_ms"] if o is not None and said is not None and o / 1000 <= said]
        since_open = None if said is None else round(said - (max(opens) if opens else 0.0), 2)
        st = next((v["status"] for m, v in marks.items() if SILENCE.search(v["status"] or "")), marks["5.0"]["status"]) or ""
        ok = since_open is not None and since_open <= 2.0 and bool(SILENCE.search(st) and RATE_HINT.search(st))
        r.check(f"{name}/silence-said", "intuitive", ok, f"input silent (signals {ev['signals']}); silence said {said} s after the event, "
                f"{since_open} s after the input's last open; status {st!r}; fell back {ev['fell_back']}, rate at end {ev['end']['rate']}")
    else:
        bad = [f"{m} s: {v['status']!r}" for m, v in marks.items() if SILENCE.search(v["status"] or "")]
        r.check(f"{name}/no-false-silence", "intuitive", not bad, f"input not silent (signals {ev['signals']}); " +
                ("silence said anyway: " + "; ".join(bad) if bad else f"status at 2 s {marks['2.0']['status']!r}"))


def judge_silent_take(r, row):
    """Intuitive: Record never reports a take of digital silence as a plain success: a take with no pulses and
    (nearly) all exact zeros must be said to be silent when it stops."""
    n = row["take"]
    st = row.get("status_after_stop") or ""
    dead = row["clips"] and not row.get("found") and (row.get("zero_fraction") or 0) > 0.99
    if dead:
        r.check(f"{n}/silent-take-said", "intuitive", bool(SILENCE.search(st)),
                f"the take is {row.get('zero_fraction')} exact zeros, no pulses; status after Stop {st!r} (at press {row['status_at_press']!r})")
    else:
        r.check(f"{n}/silent-take-said", "intuitive", None if not row["clips"] else not SILENCE.search(st) or not row.get("found"),
                f"take has {row.get('found', 0)} pulses, zero fraction {row.get('zero_fraction')}; status after Stop {st!r}")


def s3_step(r, rate, label, insist=False):
    """One rate Apply, watched, then a take. `insist`: the user chose again the rate SoundCraft left because it
    was silent; a silent take is then the expected result (the interface still runs at another rate), so the
    take is judged only on being said to be silent, and its pulses are INFO."""
    t0 = time.time()
    rep = r.apply(sample_rate=rate)
    dev = (rep or {}).get("device") or {}
    if dev.get("sample_rate") != rate:
        r.check(f"S3-{label}/device-rate", "data", None, f"asked {rate}, the device runs at {dev.get('sample_rate')} (refused?) reply {str(rep)[:200]}")
    ev = r.watch(f"S3-{label}", t0, 5.0, rep)
    r.judge_event(ev)
    row = r.take(f"S3-take-{label}", 6.0)
    if insist:
        judge_silent_take(r, row)
        r.check(f"S3-take-{label}/pulses", "data", None, f"{row.get('found', 0)}/{row.get('expected', 0)} pulses, zero fraction "
                f"{row.get('zero_fraction')}, status at press {row['status_at_press']!r}")
    else:
        r.judge_take(row)
    r.check(f"S3-take-{label}/pulse-spacing", "data", None,
            f"device rate {row['rate']}, take file rate {row.get('take_rate')}, clip {row.get('clip_len_s')} s; spacing on the timeline "
            f"{sorted(set(b - a for a, b in zip(row.get('errors', [])[:-1], row.get('errors', [])[1:])))[:5]} samples off {int(PERIOD * SR)}")
    return ev, row


def s3(r):
    with_base(r)
    ev, _ = s3_step(r, 44_100, "rate44100")
    if ev["fell_back"] or ev["end"]["rate"] == 48_000:
        r.say("S3: SoundCraft went back to 48 kHz on its own; the user chooses 44.1 kHz again")
        s3_step(r, 44_100, "rate44100-again", insist=True)
    s3_step(r, 48_000, "rate48000")


def s3x(r):
    """Launch at a saved rate with no earlier signal in this run: the silence checks at launch, then a take."""
    t0 = r.t_launch + r.port_s
    r.judge_event(r.watch("S3x-launch", t0, 5.0))
    r.setup(monitor=True, seconds=12)
    time.sleep(1.0)
    r.judge_take(r.take("S3x-take", 6.0))


def s4(r):
    with_base(r)
    for b in (64, 1024, 256):
        t0 = time.time()
        rep = r.apply(buffer_size=b)
        r.judge_event(r.watch(f"S4-buf{b}", t0, 5.0, rep))
        row = r.take(f"S4-take{b}", 6.0)
        r.judge_take(row)
        r.check(f"S4-take{b}/buffer", "data", None, f"asked {b}, running {row['buffer_running']} (ASIO4ALL may keep its own buffer)")


def reconnect_click(r):
    """Open Setup > Playback Engine, find "Reconnect audio device" on the app's own screenshot, click it as a
    user would, close the window. Returns how (or why not)."""
    sc = r.sc
    sc.call("ui.set", {"show_playback_engine": True})
    time.sleep(1.2)
    png = os.path.join(r.dir, f"pe-{int(time.time())}.png")
    sc.call("ui.screenshot", {"path": png})
    time.sleep(0.8)
    try:
        words = sclib.ocr_words(png)
    except Exception as e:  # noqa: BLE001
        words, err = [], str(e)
    hit = [w for w in words if w[4].strip().lower().startswith("reconnect audio")]
    how = "no OCR available (install winocr and pillow)" if not words else "button not found by OCR"
    if hit:
        width = sclib.png_width(png)
        win = sc.window_size() or [width]
        scale = width / win[0]
        x, y, w, h, _ = hit[0]
        t = time.time()
        sc.call("ui.click", {"x": (x + w / 2) / scale, "y": (y + h / 2) / scale})
        how = "clicked"
    else:
        t = time.time()
    time.sleep(0.3)
    sc.call("ui.set", {"show_playback_engine": False})
    return how, t


def s5(r):
    base = with_base(r)
    for i in (1, 2):
        how, t0 = reconnect_click(r)
        r.say(f"S5 reconnect {i}: {how}")
        if how != "clicked":
            r.check(f"S5-reconnect{i}/click", "data", False, f"HARNESS: {how}; the scenario could not run")
            continue
        r.judge_event(r.watch(f"S5-reconnect{i}", t0, 5.0))
        r.judge_take(r.take(f"S5-take{i}", 6.0), base)


def s6(r, minutes=20, rec=10):
    base = with_base(r, seconds=rec * 60 + 4)
    rows = []
    for m in range(1, minutes + 1):
        t_next = time.time() + 60 - 9.5
        row = r.take(f"S6-min{m:02d}", 6.0)
        rows.append(row)
        r.judge_take(row, base)
        time.sleep(max(0, t_next - time.time()))
    trips = [med(x.get("trips")) for x in rows if x.get("trips")]
    r.check("S6-monitor/constant", "data", bool(trips) and len(trips) == minutes and max(trips) - min(trips) <= (base["buffer_running"] or 0),
            f"per-minute median trips {trips}")
    row = r.take(f"S6-record{rec}min", rec * 60.0)
    r.judge_take(row, base)
    errs = row.get("errors") or []
    per_min = int(60 / PERIOD)
    mins = [med(errs[i:i + per_min]) for i in range(0, len(errs), per_min)]
    trips_l = row.get("trips") or []
    tmins = [med(trips_l[i:i + per_min]) for i in range(0, len(trips_l), per_min)]
    r.check("S6-record/drift", "data", bool(mins) and max(mins) - min(mins) <= 2, f"median placement per minute {mins}")
    r.check("S6-record/trip-per-minute", "data", bool(tmins) and max(tmins) - min(tmins) <= (base["buffer_running"] or 0), f"median trip per minute {tmins}")
    r.check("S6-record/mid-health", "data", None, f"samples during the take: {row['mid_samples']}")


def s7(r, seconds=120):
    base = with_base(r, seconds=seconds + 4)
    n = max(1, (os.cpu_count() or 4) - 1)
    row = r.take(f"S7-stress{n}", float(seconds), stress=n)
    r.judge_take(row, base, strict_unchanged=True)
    r.check("S7/late-callbacks", "data", None, f"{row['late']} late callbacks in {row['callbacks']} under {n} busy workers")


def s8(r):
    """Hands-on (needs a person at the PC): unplug and replug the interface's USB while monitoring."""
    base = with_base(r)
    input("\n>>> Unplug the interface's USB cable now, then press Enter: ")
    r.watch("S8-unplug", time.time(), 5.0)  # recorded, not judged: the device is gone
    input("\n>>> Plug it back in now, then press Enter: ")
    ev = r.watch("S8-replug", time.time(), 10.0)
    r.judge_event(ev, deadline=10.0)
    r.judge_take(r.take("S8-take", 6.0), base)


if __name__ == "__main__":
    exe, out, name = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3]
    extra = sys.argv[4:]
    if name == "S0":
        run = Run(exe, out, name)
    elif name == "S1":
        run = Run(exe, out, name, buf=int(extra[0]))
    elif name == "S3":
        run = Run(exe, out, name, buf=256, rate=48_000)
    elif name == "S3x":
        run = Run(exe, out, name, buf=256, rate=int(extra[0]))
    else:
        run = Run(exe, out, name, buf=256)
    try:
        {"S0": s0, "S1": s1, "S2": s2, "S3": s3, "S3x": s3x, "S4": s4, "S5": s5,
         "S8": s8, "S6": lambda r: s6(r, *(int(x) for x in extra)), "S7": lambda r: s7(r, *(int(x) for x in extra))}[name](run)
    except Exception as e:  # noqa: BLE001
        import traceback
        run.check("harness", "data", False, f"HARNESS ERROR: {e!r}")
        run.say(traceback.format_exc())
    finally:
        run.close()
