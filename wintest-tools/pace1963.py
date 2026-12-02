"""#1963 app check (TEST ONLY): a WASAPI Exclusive output at <buffer> on the UFX; what the status line and the
control replies say at 2 s and 5 s, at launch (settings saved) and after an Apply.

usage: python pace1963.py <exe> <outdir> <buffer>
Environment: SC_OUT_DEV (the output endpoint, e.g. "喇叭 (RME Fireface UFX)"), SC_IN_DEV (the capture endpoint,
e.g. "Analog (5+6) (RME Fireface UFX)"), SC_RATE (48000).
Writes <outdir>/launch/ and <outdir>/apply/ (log.txt, app.log, result.json)."""
import json, os, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import sclib  # noqa: E402

OUT = os.environ["SC_OUT_DEV"]
INP = os.environ.get("SC_IN_DEV")
SR = int(os.environ.get("SC_RATE", "48000"))


def snap(sc):
    d = sc.ex("ui.audio_device", {})
    h = sc.call("audio.health", {})
    h = h.get("result", h)
    dev = (d or {}).get("device") or {}
    return {
        "status": sc.status(),
        "buffer_chosen": dev.get("buffer_size"),
        "buffer_running": dev.get("buffer_running"),
        "buffer_note": (d or {}).get("buffer_note"),
        "wasapi_mode": dev.get("wasapi_mode"),
        "open_error": dev.get("open_error"),
        "exclusive_pace": dev.get("exclusive_pace"),
        "health_pace": (h or {}).get("exclusive_pace") if isinstance(h, dict) else None,
        "health": (h or {}).get("health") if isinstance(h, dict) else h,
    }


def watch(sc, log, t0):
    out = {}
    for mark in (2.0, 5.0):
        time.sleep(max(0.0, t0 + mark - time.time()))
        out[f"{mark:.0f}s"] = s = snap(sc)
        log(f"[{mark:.0f}s]", s)
    return out


def run(exe, out, buf, mode):
    rd = os.path.join(out, mode)
    os.makedirs(rd, exist_ok=True)
    log = sclib.Log(os.path.join(rd, "log.txt"))
    cfg = {"system": "WASAPI", "output": OUT, "input": INP, "sample_rate": SR, "buffer_size": buf, "wasapi_mode": "exclusive"}
    pre = cfg if mode == "launch" else dict(cfg, wasapi_mode="shared")
    proc, port, secs = sclib.launch(exe, rd, pre)
    sc = sclib.SC(port)
    try:
        log(f"{mode}: buffer {buf}, control port after {secs:.1f} s")
        if mode == "apply":
            time.sleep(2.0)
            log("before Apply", snap(sc))
            t0 = time.time()
            r = sc.ex("ui.audio_device", cfg)
            log(f"Apply took {time.time() - t0:.2f} s", {k: (r or {}).get(k) for k in ("buffer_note",)}, (r or {}).get("device"))
        else:
            t0 = time.time()
        res = watch(sc, log, t0)
    finally:
        sclib.stop(proc, sc)
    lines = [l for l in sclib.log_lines(rd) if "WASAPI exclusive" in l or "audio device:" in l or " ERROR " in l or "panicked" in l]
    for l in lines:
        log("LOG", l)
    json.dump({"mode": mode, "buffer": buf, "marks": res, "log": lines}, open(os.path.join(rd, "result.json"), "w", encoding="utf-8"), indent=1, ensure_ascii=False)
    return res


if __name__ == "__main__":
    exe, out, buf = sys.argv[1], sys.argv[2], int(sys.argv[3])
    for mode in ("launch", "apply"):
        res = run(exe, out, buf, mode)
        s5 = res["5s"]
        print(f"SUMMARY {mode} buffer={buf} running={s5['buffer_running']} pace={json.dumps(s5['exclusive_pace'])} status={s5['status']!r}")
