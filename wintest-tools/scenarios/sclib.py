"""Control-port client, app launch and log reading for the ASIO4ALL scenario harness (TEST ONLY).

Standard library only (no numpy). Works on Windows and macOS.
Everything goes through SoundCraft's control port (`--control 0`): engine commands, ui.inspect,
ui.set, ui.click (egui events inside the app) and ui.screenshot (the app's own render)."""
import datetime, json, os, re, socket, subprocess, sys, time

PROXY = "http://127.0.0.1:9"  # keeps the update check away


class SC:
    def __init__(self, port, timeout=120):
        self.s = socket.create_connection(("127.0.0.1", port), timeout=timeout)
        self.f = self.s.makefile("rwb")
        self.n = 0

    def call(self, method, params=None):
        self.n += 1
        self.f.write((json.dumps({"id": self.n, "method": method, "params": params or {}}) + "\n").encode())
        self.f.flush()
        return json.loads(self.f.readline().decode())

    def ex(self, command, params=None):
        """engine.execute; returns the result, or {'_error': message}."""
        r = self.call("engine.execute", {"command": command, "params": params or {}})
        if "error" in r and r.get("ok") is not True:
            return {"_error": r["error"]}
        return r.get("result", r)

    def ok(self, command, params=None):
        r = self.ex(command, params)
        if isinstance(r, dict) and "_error" in r:
            raise RuntimeError(f"{command}: {r['_error']}")
        return r

    def status(self):
        r = self.call("ui.inspect", {}).get("result") or {}
        return r.get("status") or ""

    def window_size(self):
        r = self.call("ui.inspect", {}).get("result") or {}
        return r.get("window_size")


def launch(exe, rundir, preconfig=None):
    """Start the app with a fresh config dir in `rundir`; `preconfig` (an audio config dict) is written to
    ui.json first so the device opens at launch, as for a user whose settings were saved earlier.
    Returns (proc, port, seconds from start to the control port)."""
    os.makedirs(rundir, exist_ok=True)
    cfg, log = os.path.join(rundir, "cfg"), os.path.join(rundir, "app.log")
    os.makedirs(cfg, exist_ok=True)
    if preconfig:
        with open(os.path.join(cfg, "ui.json"), "w", encoding="utf-8") as f:
            json.dump({"audio": preconfig}, f)
    env = dict(os.environ, SOUNDCRAFT_CONFIG_DIR=cfg, HTTPS_PROXY=PROXY, HTTP_PROXY=PROXY, ALL_PROXY=PROXY)
    t0 = time.time()
    proc = subprocess.Popen([exe, "--control", "0"], stdout=open(log, "w"), stderr=subprocess.STDOUT, env=env)
    for _ in range(240):
        time.sleep(0.25)
        m = re.search(r"SOUNDCRAFT_CONTROL_PORT=(\d+)", open(log, errors="replace").read())
        if m:
            return proc, int(m.group(1)), time.time() - t0
    proc.kill()
    raise RuntimeError("no control port")


def stop(proc, sc=None):
    try:
        if sc:
            sc.call("app.quit", {})
        proc.wait(timeout=15)
    except Exception:  # noqa: BLE001
        proc.terminate()
        try:
            proc.wait(timeout=8)
        except Exception:  # noqa: BLE001
            proc.kill()


class Log:
    def __init__(self, path):
        self.f = open(path, "a", encoding="utf-8")

    def __call__(self, *a):
        s = " ".join(x if isinstance(x, str) else json.dumps(x, default=str) for x in a)
        print(s, flush=True)
        self.f.write(s + "\n")
        self.f.flush()


def stamp(line):
    """UTC timestamp of an app log line, or None."""
    m = re.match(r"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?)Z", line)
    if not m:
        return None
    s = m.group(1)
    if "." in s:  # fromisoformat on older Pythons takes at most 6 fraction digits
        head, frac = s.split(".")
        s = head + "." + frac[:6]
    return datetime.datetime.fromisoformat(s).replace(tzinfo=datetime.timezone.utc).timestamp()


def log_lines(rundir):
    """The app's log: its own log file in the config dir if it writes one, else its stdout."""
    import glob
    for p in sorted(glob.glob(os.path.join(rundir, "cfg", "logs", "*.log"))) + [os.path.join(rundir, "app.log")]:
        if os.path.exists(p) and os.path.getsize(p) > 0:
            return open(p, encoding="utf-8", errors="replace").read().splitlines()
    return []


def ocr_words(png):
    """[(x, y, w, h, text)] for each OCR line of a screenshot, in image pixels. Windows: winocr + Pillow.
    macOS: SC_OCR (a Vision OCR tool printing `x y w h<TAB>text`). Empty when no OCR is available."""
    if sys.platform == "win32":
        try:
            import winocr
            from PIL import Image
        except ImportError:
            return []
        r = winocr.recognize_pil_sync(Image.open(png), "en")
        out = []
        for line in r["lines"]:
            ws = line["words"]
            if not ws:
                continue
            x0 = min(w["bounding_rect"]["x"] for w in ws); y0 = min(w["bounding_rect"]["y"] for w in ws)
            x1 = max(w["bounding_rect"]["x"] + w["bounding_rect"]["width"] for w in ws)
            y1 = max(w["bounding_rect"]["y"] + w["bounding_rect"]["height"] for w in ws)
            out.append((int(x0), int(y0), int(x1 - x0), int(y1 - y0), line["text"]))
        return out
    tool = os.environ.get("SC_OCR")
    if not tool or not os.path.exists(tool):
        return []
    rows = []
    for line in subprocess.run([tool, png], capture_output=True, text=True).stdout.splitlines():
        m = re.match(r"(-?\d+) (-?\d+) (\d+) (\d+)\t(.*)", line)
        if m:
            rows.append((*map(int, m.groups()[:4]), m.group(5)))
    return rows


def png_width(path):
    with open(path, "rb") as f:
        head = f.read(24)
    import struct
    return struct.unpack(">I", head[16:20])[0]
