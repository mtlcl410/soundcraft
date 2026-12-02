"""Audit harness: control-port client and helpers for SoundCraft (local only, injected input, window-only shots).

Everything goes through SoundCraft's control port (`--control 0`): engine commands, ui.inspect, ui.menu.list /
ui.menu.invoke, injected ui.key / ui.click (egui events inside the app, never CGEvents), ui.screenshot (the app's
own render of its window only)."""
import json, os, socket, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))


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
        """engine.execute; returns result or {'_error': msg}."""
        r = self.call("engine.execute", {"command": command, "params": params or {}})
        if "error" in r and r.get("ok") is not True:
            return {"_error": r["error"]}
        return r.get("result", r)

    def ok(self, command, params=None):
        r = self.ex(command, params)
        if isinstance(r, dict) and "_error" in r:
            raise RuntimeError(f"{command}: {r['_error']}")
        return r

    # --- UI ---
    def inspect(self):
        return self.call("ui.inspect", {}).get("result") or {}

    def menus(self):
        return self.call("ui.menu.list", {}).get("result") or []

    def menu(self, path):
        return self.call("ui.menu.invoke", {"path": path})

    def key(self, k, settle=0.35, **mods):
        r = self.call("ui.key", dict(key=k, **mods)); time.sleep(settle); return r

    def click(self, x, y, settle=0.4, **kw):
        r = self.call("ui.click", dict(x=x, y=y, **kw)); time.sleep(settle); return r

    def shot(self, path, settle=0.6):
        time.sleep(settle)
        return self.call("ui.screenshot", {"path": path})

    def status_line(self):
        return self.inspect().get("status", "")

    def transport(self):
        return self.ex("transport.status", {})


def launch(exe, rundir):
    """Start a release build with a fresh config dir; returns (proc, port)."""
    import re
    os.makedirs(rundir, exist_ok=True)
    cfg, log = os.path.join(rundir, "cfg"), os.path.join(rundir, "app.log")
    env = dict(os.environ, SOUNDCRAFT_CONFIG_DIR=cfg)
    proc = subprocess.Popen([exe, "--control", "0"], stdout=open(log, "w"), stderr=subprocess.STDOUT, env=env)
    for _ in range(120):
        time.sleep(0.5)
        m = re.search(r"SOUNDCRAFT_CONTROL_PORT=(\d+)", open(log, errors="replace").read())
        if m:
            return proc, int(m.group(1))
    proc.kill()
    raise RuntimeError("no control port")


def stop(proc, sc=None):
    try:
        if sc: sc.call("app.quit", {})
        proc.wait(timeout=8)
    except Exception:
        proc.terminate()
        try: proc.wait(timeout=8)
        except Exception: proc.kill()


def find_widgets(node, pred, out=None):
    """Walk ui.inspect output; collect dicts satisfying pred."""
    out = [] if out is None else out
    if isinstance(node, dict):
        if pred(node): out.append(node)
        for v in node.values(): find_widgets(v, pred, out)
    elif isinstance(node, list):
        for v in node: find_widgets(v, pred, out)
    return out


class Log:
    def __init__(self, path):
        # UTF-8, not the console code page: a cp950 log cannot hold "›" (Playback Engine › Apply).
        self.f = open(path, "a", encoding="utf-8")
        try:
            sys.stdout.reconfigure(errors="replace")
        except (AttributeError, ValueError):
            pass

    def __call__(self, *a):
        s = " ".join(x if isinstance(x, str) else json.dumps(x, default=str) for x in a)
        print(s, flush=True); self.f.write(s + "\n"); self.f.flush()


def saved(sc, path):
    """Save the session to `path` and return its JSON (edit flags, tracks, sources, playlists)."""
    r = sc.ex("session.save_as", {"path": path})
    time.sleep(0.4)
    return json.load(open(path, encoding="utf-8"))


def arms(sc):
    r = sc.call("session.inspect", {}).get("result") or {}
    return {t["name"]: (t["record_arm"], t.get("input_monitor")) for t in r.get("tracks", [])}


def imon(sc, track):
    """Current TrackInput (input monitor) state, read by toggling twice (no read-only accessor on main)."""
    v = sc.ex("mix.input_monitor", {"tracks": [track]}).get("value")
    sc.ex("mix.input_monitor", {"tracks": [track]})
    return not v


def arm(sc, track):
    return sc.ex("track.inspect", {"track": track}).get("record_arm")
