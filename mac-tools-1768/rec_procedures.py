"""Recording-chapter procedures on real hardware (Pro Tools Reference Guide p.787-807, 838).

RME Fireface UFX, Core Audio, 48 kHz, buffer 256. Loop: track "src" plays a pulse train to Main; TotalMix mirrors
Main to Out 3; TRS cable Out 3 -> In 5; record tracks take In 5 (stereo: In 5-6). Record tracks' output is "none"
so the loop cannot feed back. All input is injected through the control port (engine commands, ui.click on the
Transport, ui.key); no CGEvents.

usage (wrap with the UFX lock):
  python3 ~/sc-results4/ufx_lock.py ~/sc-venv/bin/python3 rec_procedures.py <exe> <outdir> [scenario ...]
Each scenario launches a fresh app with a fresh config and writes <outdir>/<scenario>/{result.json,app.log,shots,...}."""
import glob, json, os, sys, time, wave
import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sclib  # noqa: E402

SR = 48_000
# Windows (or another interface): SC_SYSTEM=WASAPI|ASIO, SC_DEV=<device name>, SC_IN=<loopback input, e.g. In 3>.
DEV = os.environ.get("SC_DEV", "Fireface UFX (23693403)")
SYSTEM = os.environ.get("SC_SYSTEM", "CoreAudio")
IN = os.environ.get("SC_IN", "In 5")
# WASAPI names the two endpoints apart: SC_OUT_DEV / SC_IN_DEV (default: DEV for both).
OUT_DEV = os.environ.get("SC_OUT_DEV", DEV)
IN_DEV = os.environ.get("SC_IN_DEV", DEV)
BUF = 256
REC = (1260, 22)   # Edit window toolbar Record key (1600x930 window)
PLAY = (1219, 22)
STOP = (1178, 22)
THRESH = 0.03


def write_source(path, seconds=20.0, every=0.25):
    """Stereo pulse train: a -20 dBFS click every `every` s, so any recorded span has pulses in it."""
    n = int(seconds * SR)
    x = np.zeros((n, 2))
    for p in range(int(0.1 * SR), n, int(every * SR)):
        x[p, :] = 0.1
    with wave.open(path, "wb") as w:
        w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR)
        w.writeframes((x * 32767).astype("<i2").tobytes())


def read_wav(path):
    sys.path.insert(0, os.path.expanduser("~/sc-handoff/tools"))
    from take_place import read_wav as rw
    return rw(path)


class Run:
    def __init__(self, exe, out, name):
        self.dir = os.path.join(out, name)
        os.makedirs(os.path.join(self.dir, "shots"), exist_ok=True)
        self.say = sclib.Log(os.path.join(self.dir, "log.txt"))
        self.proc, port = sclib.launch(exe, self.dir)
        self.sc = sclib.SC(port)
        self.res = {"scenario": name, "checks": []}
        self.sess = os.path.join(self.dir, "s.scraft")

    def check(self, cid, what, ok, detail):
        self.res["checks"].append({"id": cid, "what": what, "ok": ok, "detail": detail})
        self.say(f"[{'PASS' if ok else 'FAIL' if ok is False else 'INFO'}] {cid} {what}: {detail}")

    def setup(self, tracks=(("Gtr", "mono", IN),)):
        sc = self.sc
        r = sc.ex("ui.audio_device", {"system": SYSTEM, "output": OUT_DEV, "input": IN_DEV, "sample_rate": SR, "buffer_size": BUF})
        self.say("device:", json.dumps(r.get("device")))
        src = os.path.join(self.dir, "source.wav")
        write_source(src)
        sc.ok("file.import_audio", {"path": src, "new_tracks": True, "at": 0})
        for name, fmt, inp in tracks:
            sc.ok("track.new", {"format": fmt, "kind": "audio", "name": name})
            sc.ok("track.input", {"tracks": [name], "input": inp})
            sc.ok("track.output", {"tracks": [name], "output": "none"})
        sc.ok("session.save_as", {"path": self.sess})
        time.sleep(1.0)

    def state(self):
        self.sc.ex("session.save", {})
        time.sleep(0.4)
        s = json.load(open(self.sess, encoding="utf-8"))
        src = {v["id"]: v for v in s["sources"]}
        out = {"tracks": {}, "sources": [{"name": v.get("name"), "path": v.get("path"), "frames": v.get("frames")} for v in s["sources"]]}
        for t in s["tracks"]:
            pls = []
            for pl in t["playlists"]:
                cl = []
                for c in pl["clips"]:
                    a = c["content"].get("Audio")
                    if a:
                        sv = src.get(a["source"], {})
                        cl.append({"name": c.get("name"), "start": c["start"], "len": c["length"], "offset": a["offset"],
                                   "file": sv.get("path"), "file_frames": sv.get("frames")})
                pls.append({"name": pl.get("name"), "clips": cl})
            out["tracks"][t["name"]] = {"playlists": pls, "active": t.get("active_playlist", 0)}
        out["files"] = sorted(os.path.basename(f) for f in glob.glob(os.path.join(self.dir, "Audio Files", "*")))
        out["undo"] = (self.sc.call("session.inspect", {}).get("result") or {}).get("undo")
        return out

    def clips(self, track, playlist=None):
        st = self.state()["tracks"][track]
        return st["playlists"][st["active"] if playlist is None else playlist]["clips"]

    def pulses(self, clip):
        """Pulses (timeline samples) heard in a clip's span of its file."""
        _, x = read_wav(os.path.join(self.dir, clip["file"]))
        seg = x[clip["offset"]:clip["offset"] + clip["len"], 0]
        idx, last = [], -10 ** 9
        for i in np.flatnonzero(np.abs(seg) > THRESH):
            if i - last > 400:
                idx.append(int(i) + clip["start"])
            last = i
        return idx

    def transport(self):
        return self.sc.ex("transport.status", {})

    def wait_pos(self, at, timeout=20):
        t0 = time.time()
        while time.time() - t0 < timeout:
            r = self.transport()
            if r.get("position", 0) >= at or not r.get("playing"):
                return r
            time.sleep(0.005)
        return self.transport()

    def watch(self, seconds):
        """Poll transport.status for `seconds`; returns the samples (t, playing, recording, position)."""
        t0, out = time.time(), []
        while time.time() - t0 < seconds:
            r = self.transport()
            out.append((round(time.time() - t0, 3), r.get("playing"), r.get("recording"), r.get("position")))
            time.sleep(0.02)
        return out

    def shot(self, name):
        return self.sc.shot(os.path.join(self.dir, "shots", name + ".png"))

    def done(self):
        json.dump(self.res, open(os.path.join(self.dir, "result.json"), "w"), indent=1, default=str)
        sclib.stop(self.proc, self.sc)


def s(sec):
    return int(sec * SR)


# ---------------------------------------------------------------- scenarios

def basic(exe, out):
    """p.787-788 Basic Recording Steps + playback + p.788 Undo + p.797 additional take + p.774 names + p.798 append."""
    r = Run(exe, out, "basic")
    sc = r.sc
    r.setup()
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    sc.ok("transport.rtz", {})
    before = r.state()
    # Step 7: click Record in the Transport. PT: the Record key flashes (Record Ready); nothing plays yet.
    sc.click(*REC, settle=0.0)
    w = r.watch(1.0)
    r.shot("b07-after-record-click")
    started = any(p for _, p, _, _ in w)
    r.check("R-BAS-7", "Record click from stop arms (Record Ready) without starting (p.788 step 7)", not started,
            f"transport after Record click: first={w[0]}, last={w[-1]}")
    # Step 9: click Play. PT: recording starts now.
    sc.click(*PLAY, settle=0.0)
    w2 = r.watch(3.0)
    r.check("R-BAS-9", "Play starts recording (p.788 step 9)", bool(w2[-1][1] and w2[-1][2]), f"last={w2[-1]}")
    # Step 11: Spacebar stops.
    sc.key("Space", settle=0.0)
    time.sleep(2.5)
    st = r.state()
    cl = r.clips("Gtr")
    r.check("R-BAS-11", "Stop places a clip on the playlist and a file in Audio Files (p.788 step 11)", len(cl) == 1 and len(st["files"]) >= 1,
            f"clips={cl} files={st['files']}")
    if cl:
        p = r.pulses(cl[0])
        r.check("R-BAS-AUD", "Take holds the source audio (pulses every 0.25 s)", len(p) >= 8, f"{len(p)} pulses in {cl[0]['len'] / SR:.2f} s")
        r.check("R-NAME-1", "File and clip named <track>_01 (p.774)", "Gtr_01" in (cl[0]["file"] or "") and (cl[0]["name"] or "").startswith("Gtr_01"),
                f"clip name={cl[0]['name']} file={cl[0]['file']}")
    r.check("R-UNDO-LBL", "Edit menu names the step 'Undo Record Audio' (p.788)", None, f"undo stack top: {json.dumps(st['undo'])[:300]}")
    r.shot("b11-after-stop")
    # Playback steps (p.788): disarm, RTZ, Play.
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": False})
    sc.ok("transport.rtz", {})
    sc.click(*PLAY, settle=0.0)
    w3 = r.watch(1.0)
    sc.ok("transport.stop", {})
    r.check("R-PLAYBACK", "Disarm, RTZ, Play plays the session (p.788)", bool(w3[-1][1]) and not w3[-1][2], f"last={w3[-1]}")
    # Undo (p.788): playlist restored; Redo brings it back.
    sc.ok("edit.undo", {})
    time.sleep(0.5)
    cu = r.clips("Gtr")
    r.check("R-UNDO", "Edit > Undo after a take removes it from the playlist (p.788)", len(cu) == 0, f"clips after undo={cu}")
    sc.ok("edit.redo", {})
    time.sleep(0.5)
    # Additional take, Normal mode (p.797-798): new file Gtr_02, old one stays in the Clip List.
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    sc.ok("transport.rtz", {})
    sc.ok("transport.record", {})
    if not r.transport().get("playing"):
        sc.ok("transport.play", {})
    time.sleep(2.0)
    sc.ok("transport.stop", {})
    time.sleep(2.5)
    st2 = r.state()
    c2 = r.clips("Gtr")
    names = [x["name"] for x in st2["sources"]]
    r.check("R-TAKE2", "Second take: new file Gtr_02 on the playlist, Gtr_01 still in the Clip List (p.797-798, p.774)",
            any("Gtr_02" in (c["file"] or "") for c in c2) and any("Gtr_01" in (n or "") for n in names),
            f"playlist clips={[(c['name'], c['start'], c['len']) for c in c2]} sources={names}")
    # Rename the track: later takes take the new name (p.774).
    sc.ok("track.rename", {"track": "Gtr", "name": "Lead"})
    sc.ok("transport.go_to_end", {})
    end_at = r.transport().get("position")
    sc.ok("transport.record", {})
    if not r.transport().get("playing"):
        sc.ok("transport.play", {})
    time.sleep(1.5)
    sc.ok("transport.stop", {})
    time.sleep(2.5)
    c3 = r.clips("Lead")
    last = max(c3, key=lambda c: c["start"]) if c3 else None
    r.check("R-NAME-REN", "After renaming the track, the new take is named after the new name (p.774)", bool(last and "Lead" in (last["file"] or "")),
            f"last clip={last}")
    r.check("R-APPEND", "Go to End then record appends after the session end (p.798)", bool(last and last["start"] >= (end_at or 0) - s(0.05)),
            f"go_to_end position={end_at} last clip start={last and last['start']}")
    r.done()


def keys(exe, out):
    """p.789 Recording Shortcuts: F12, Cmd+Space, Cmd+Shift+Space (half speed), Cmd+Period cancel; p.776 arm while playing."""
    r = Run(exe, out, "keys")
    sc = r.sc
    r.setup()
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    for label, k, m in [("F12", "F12", {}), ("Cmd+Space", "Space", {"cmd": True})]:
        sc.ok("transport.rtz", {})
        sc.key(k, settle=0.0, **m)
        w = r.watch(1.2)
        sc.ok("transport.stop", {})
        time.sleep(2.0)
        r.check(f"R-KEY-{label}", f"{label} starts recording (p.789)", bool(w[-1][1] and w[-1][2]), f"last={w[-1]}")
    # Half-speed record: Cmd+Shift+Space. PT: records with existing material at half speed.
    sc.ok("transport.rtz", {})
    sc.key("Space", settle=0.0, cmd=True, shift=True)
    t0 = time.time(); w = r.watch(2.0)
    sc.ok("transport.stop", {})
    time.sleep(2.0)
    pos = w[-1][3] or 0
    rate = pos / SR / (w[-1][0] or 1)
    r.check("R-HALF", "Cmd+Shift+Space records at half speed (p.789, p.807)", bool(w[-1][2]) and 0.4 < rate < 0.6,
            f"recording={w[-1][2]} transport speed ~{rate:.2f}x (position {pos} after {w[-1][0]} s)")
    # Cancel take Cmd+Period (p.789): known #1821.
    n0 = len(r.clips("Gtr")); f0 = len(r.state()["files"])
    sc.ok("transport.rtz", {})
    sc.ok("transport.record", {})
    time.sleep(1.5)
    sc.key("Period", settle=0.0, cmd=True)
    w = r.watch(1.0)
    sc.ok("transport.stop", {}); time.sleep(2.0)
    st = r.state()
    r.check("R-CANCEL", "Cmd+Period cancels the take: no clip, no file (p.789)", len(r.clips("Gtr")) == n0 and len(st["files"]) == f0,
            f"after Cmd+Period transport={w[-1]}; clips {n0}->{len(r.clips('Gtr'))}, files {f0}->{len(st['files'])}")
    # Record-enable an audio track during playback, Normal mode (p.776: not allowed unless a punch mode).
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": False})
    sc.ok("transport.rtz", {}); sc.ok("transport.play", {}); time.sleep(0.5)
    a = sc.ex("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    armed = sc.ex("track.inspect", {"track": "Gtr"}).get("record_arm")
    sc.ok("transport.stop", {})
    r.check("R-ARM-PLAY", "Audio record enable during playback in Normal mode (PT: refused unless QuickPunch)", None,
            f"mix.record_arm during play -> {a}; armed={armed}")
    # No armed track: Record explains.
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": False})
    sc.click(*REC)
    r.shot("k-no-armed-hint")
    r.check("R-NOARM", "Record with nothing armed says why", None, f"status='{sc.status_line()}'")
    r.done()


def punch_range(exe, out):
    """p.796-797 Audio Punch Recording Over a Specified Range, with pre/post-roll (p.794-795)."""
    r = Run(exe, out, "punch_range")
    sc = r.sc
    r.setup()
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    # An existing take 0-8 s to punch into.
    sc.ok("transport.rtz", {}); sc.ok("transport.record", {}); r.wait_pos(s(8.0)); sc.ok("transport.stop", {}); time.sleep(2.5)
    base = r.clips("Gtr")
    sc.ok("options.pre_roll", {"length": s(1.0)}); sc.ok("options.post_roll", {"length": s(1.0)})
    sc.ok("options.pre_post_roll", {"value": True})
    sc.ok("edit.select", {"tracks": ["Gtr"], "start": s(4.0), "end": s(6.0)})
    r.shot("p-selection")
    sc.click(*REC, settle=0.0)
    w = r.watch(7.0)
    first_play = next((x for x in w if x[1]), None)
    rec_any = [x for x in w if x[2]]
    stopped = next((x for x in w if first_play and x[0] > first_play[0] and not x[1]), None)
    r.check("R-PUNCH-PRE", "Playback starts at punch-in minus pre-roll (3.0 s) (p.796)", bool(first_play and abs(first_play[3] - s(3.0)) < s(0.3)),
            f"first playing sample={first_play}")
    r.check("R-PUNCH-POST", "Transport stops after the post-roll (7.0 s) by itself (p.796)", bool(stopped),
            f"stopped sample={stopped}; last={w[-1]}; max position={max(x[3] or 0 for x in w)}")
    time.sleep(2.0)
    c = r.clips("Gtr")
    new = [x for x in c if x["file"] and not any(x["file"] == b["file"] for b in base)]
    r.check("R-PUNCH-RANGE", "New clip covers exactly 4.0-6.0 s (p.797)", bool(new and abs(new[0]["start"] - s(4.0)) < 64 and abs(new[0]["len"] - s(2.0)) < 64),
            f"new clips={new}")
    kept = [x for x in c if any(x["file"] == b["file"] for b in base)]
    r.check("R-PUNCH-NONDESTR", "Material around the punch stays; the old file is untouched (p.797)",
            bool(kept) and any(x["start"] == 0 for x in kept) and any(x["start"] + x["len"] >= s(7.9) for x in kept),
            f"old-file clips={[(x['start'], x['len']) for x in kept]}")
    r.check("R-PUNCH-UNDO", "Undo stack after punch", None, json.dumps(r.state()["undo"])[:300])
    # Loop Playback is ignored when recording (p.801): loop playback on, loop record off.
    sc.ok("options.pre_post_roll", {"value": False})
    sc.ok("options.loop_playback", {"value": True})
    sc.ok("edit.select", {"tracks": ["Gtr"], "start": s(2.0), "end": s(3.0)})
    sc.ok("transport.record", {})
    w = r.watch(3.0)
    sc.ok("transport.stop", {}); time.sleep(2.0)
    r.check("R-LOOPPLAY-IGNORED", "With Loop Playback on (Loop Record off), recording a 1 s range does not loop (p.801)",
            not w[-1][1] or (w[-1][3] or 0) > s(3.0), f"after 3 s: {w[-1]}")
    r.done()


def quickpunch(exe, out):
    """p.838-839 Recording with QuickPunch; p.835 names; p.772 QuickPunch mode on vs off."""
    r = Run(exe, out, "quickpunch")
    sc = r.sc
    r.setup()
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    for mode in (True, False):
        sc.ok("options.quickpunch", {"value": mode})
        n0 = len(r.state()["files"])
        sc.ok("transport.rtz", {})
        sc.click(*PLAY)
        marks = []
        for at in (1.0, 2.0, 3.0, 4.0):
            r.wait_pos(s(at))
            sc.click(*REC, settle=0.0)
            marks.append(r.transport())
        w = r.watch(1.0)
        if mode:
            r.shot("q-after-punches")
        sc.ok("transport.stop", {}); time.sleep(2.5)
        st = r.state()
        c = sorted(r.clips("Gtr"), key=lambda x: x["start"])
        tag = "on" if mode else "off"
        r.check(f"R-QP-PLAYS-{tag}", f"QuickPunch {tag}: transport keeps playing through 2 punch-ins and 2 punch-outs (p.838 step 7)",
                all(m.get("playing") for m in marks) and bool(w[-1][1]), f"at each click={marks}; after={w[-1]}")
        r.check(f"R-QP-CLIPS-{tag}", f"QuickPunch {tag}: two clips at ~1-2 s and ~3-4 s (p.838)",
                len([x for x in c if s(0.8) < x["start"] < s(3.2)]) >= 2, f"clips={[(x['name'], x['start'], x['len'], x['offset'], x['file']) for x in c]}")
        r.check(f"R-QP-FILES-{tag}", f"QuickPunch {tag}: files written in the pass (PT: one file per pass)", None,
                f"new files: {len(st['files']) - n0}; files={st['files']}")
        if mode and c:
            r.check("R-QP-NAMES", "Punch clips named <track>_NN-01, -02 (p.835)", None, f"names={[x['name'] for x in c]}")
            r.check("R-QP-PARENT", "The parent file starts at play start, so a punch clip can be trimmed open (p.839)",
                    any(x["offset"] > s(0.5) for x in c), f"offsets={[x['offset'] for x in c]} file frames={[x['file_frames'] for x in c]}")
        sc.ok("edit.select_all", {}); sc.ok("edit.clear", {}); sc.ok("edit.select_none", {})
    r.done()


def loop_rec(exe, out):
    """p.799-801 Loop Recording Audio."""
    r = Run(exe, out, "loop_rec")
    sc = r.sc
    r.setup()
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    sc.ok("options.loop_record", {"value": True})
    sc.ok("options.pre_roll", {"length": s(1.0)}); sc.ok("options.pre_post_roll", {"value": True})
    sc.ok("edit.select", {"tracks": ["Gtr"], "start": s(2.0), "end": s(4.0)})
    sc.ok("transport.record", {})
    w = r.watch(7.3)   # pre-roll 1 s + 3 passes of 2 s + 0.3 s into a 4th (less than half: PT discards it)
    r.shot("l-loop-recording")
    first = next((x for x in w if x[1]), None)
    r.check("R-LOOP-PREROLL", "First pass starts at loop start minus pre-roll (1.0 s) (p.800)", bool(first and abs(first[3] - s(1.0)) < s(0.3)),
            f"first playing sample={first}")
    wraps = sum(1 for a, b in zip(w, w[1:]) if (a[3] or 0) > (b[3] or 0) + s(0.5))
    r.check("R-LOOP-WRAPS", "Transport loops back to the start at the end point while recording (p.800 step 7)", wraps >= 2, f"{wraps} wraps")
    sc.ok("transport.stop", {}); time.sleep(3.0)
    st = r.state()
    tr = st["tracks"]["Gtr"]
    allc = [(pi, c["name"], c["start"], c["len"]) for pi, pl in enumerate(tr["playlists"]) for c in pl["clips"]]
    r.check("R-LOOP-TAKES", "Each pass is a numbered take; the last kept take is on the active playlist (p.800)", None,
            f"playlists={len(tr['playlists'])} active={tr['active']} clips={allc} sources={[x['name'] for x in st['sources']]}")
    r.check("R-LOOP-HALF", "A pass stopped before its midpoint is discarded (p.800): expect 3 takes", None,
            f"takes found={len([c for c in allc if c[2] == s(2.0)])}")
    r.done()


def playlist(exe, out):
    """p.799 Recording to a New Playlist; p.789 multiple tracks; p.774 stereo names; p.779 Audio Files folder."""
    r = Run(exe, out, "playlist")
    sc = r.sc
    r.setup(tracks=(("Gtr", "mono", "In 5"), ("Keys", "stereo", "In 5-6")))
    sc.ok("mix.record_arm", {"tracks": ["Gtr", "Keys"], "value": True})
    sc.ok("transport.rtz", {}); sc.ok("transport.record", {}); time.sleep(2.0); sc.ok("transport.stop", {}); time.sleep(2.5)
    st = r.state()
    r.check("R-MULTI", "Two armed tracks: one new file and clip each (p.789)", len(r.clips("Gtr")) == 1 and len(r.clips("Keys")) == 1,
            f"files={st['files']}")
    kc = r.clips("Keys")
    if kc:
        _, x = read_wav(os.path.join(r.dir, kc[0]["file"]))
        r.check("R-STEREO", "Stereo track: PT writes one mono file per channel with .L/.R (p.774, p.787)", None,
                f"file={kc[0]['file']} channels={x.shape[1]}")
    r.check("R-AUDIOFILES", "Takes go to the Audio Files folder inside the session folder (p.779)",
            all((c["file"] or "").startswith("Audio Files/") for c in r.clips("Gtr") + kc), f"{[c['file'] for c in r.clips('Gtr') + kc]}")
    old = r.clips("Gtr")
    sc.ok("mix.record_arm", {"tracks": ["Keys"], "value": False})
    p = sc.ex("track.playlist_new", {"track": "Gtr", "name": "Gtr take B"})
    sc.ok("transport.rtz", {}); sc.ok("transport.record", {}); time.sleep(1.5); sc.ok("transport.stop", {}); time.sleep(2.5)
    st = r.state()["tracks"]["Gtr"]
    r.check("R-NEWPL", "New playlist, record: take lands on the new playlist; the old playlist keeps its clip (p.799)",
            len(st["playlists"]) == 2 and len(st["playlists"][st["active"]]["clips"]) == 1 and st["playlists"][0]["clips"] == old,
            f"playlist_new -> {p}; playlists={[(pl['name'], [(c['name'], c['start']) for c in pl['clips']]) for pl in st['playlists']]} active={st['active']}")
    r.done()


SCEN = {"basic": basic, "keys": keys, "punch_range": punch_range, "quickpunch": quickpunch, "loop_rec": loop_rec, "playlist": playlist}



def undo_passes(exe, out):
    """p.788: Undo after Loop Record discards all takes of the pass; after QuickPunch, all punches of the last pass."""
    r = Run(exe, out, "undo_passes")
    sc = r.sc
    r.setup()
    sc.ok("mix.record_arm", {"tracks": ["Gtr"], "value": True})
    # QuickPunch: two punches in one pass, then one Undo.
    sc.ok("options.quickpunch", {"value": True})
    sc.ok("transport.rtz", {}); sc.click(*PLAY)
    for at in (1.0, 2.0, 3.0, 4.0):
        r.wait_pos(s(at)); sc.click(*REC, settle=0.0)
    time.sleep(0.5); sc.ok("transport.stop", {}); time.sleep(2.5)
    n = len(r.clips("Gtr"))
    sc.ok("edit.undo", {}); time.sleep(0.5)
    m = len(r.clips("Gtr"))
    r.check("R-UNDO-QP", "One Undo after a QuickPunch pass removes all its punches (p.788)", n >= 2 and m == 0, f"clips before undo={n} after one undo={m}")
    sc.ok("options.quickpunch", {"value": False})
    sc.ok("edit.select_all", {}); sc.ok("edit.clear", {}); sc.ok("edit.select_none", {})
    # Loop record: 3 passes, then one Undo.
    sc.ok("options.loop_record", {"value": True})
    sc.ok("edit.select", {"tracks": ["Gtr"], "start": s(2.0), "end": s(4.0)})
    before = r.state()["tracks"]["Gtr"]
    sc.ok("transport.record", {}); time.sleep(6.3); sc.ok("transport.stop", {}); time.sleep(3.0)
    mid = r.state()["tracks"]["Gtr"]
    sc.ok("edit.undo", {}); time.sleep(0.5)
    after = r.state()["tracks"]["Gtr"]
    cnt = lambda t: sum(len(p["clips"]) for p in t["playlists"])
    r.check("R-UNDO-LOOP", "One Undo after a Loop Record pass removes all its takes (p.788)", cnt(after) == cnt(before),
            f"clips: before={cnt(before)} after recording={cnt(mid)} (playlists {len(mid['playlists'])}) after one undo={cnt(after)} (playlists {len(after['playlists'])})")
    r.done()


SCEN["undo_passes"] = undo_passes


if __name__ == "__main__":
    exe, out = os.path.expanduser(sys.argv[1]), os.path.abspath(sys.argv[2])
    for name in sys.argv[3:] or list(SCEN):
        try:
            SCEN[name](exe, out)
        except Exception as e:  # keep going: one scenario failing must not hide the others
            import traceback
            print(f"!! scenario {name} raised: {e}")
            traceback.print_exc()
