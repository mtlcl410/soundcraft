"""Minimal control-channel client and launcher (no numpy), after ~/sc-handoff/tools."""
import json, os, re, socket, subprocess, time
class SC:
    def __init__(self, port):
        self.s = socket.create_connection(("127.0.0.1", port), timeout=120); self.f = self.s.makefile("rwb"); self.n = 0
    def call(self, method, params):
        self.n += 1
        self.f.write((json.dumps({"id": self.n, "method": method, "params": params}) + "\n").encode()); self.f.flush()
        return json.loads(self.f.readline().decode())
    def ex(self, command, params=None):
        r = self.call("engine.execute", {"command": command, "params": params or {}})
        if not r.get("ok", True) and "error" in r: raise RuntimeError(f"{command}: {r['error']}")
        return r.get("result", r)
def launch(exe, cfg, log):
    env = dict(os.environ, SOUNDCRAFT_CONFIG_DIR=cfg)
    proc = subprocess.Popen([exe, "--control", "0"], stdout=open(log, "w"), stderr=subprocess.STDOUT, env=env)
    for _ in range(120):
        time.sleep(0.5)
        m = re.search(r"SOUNDCRAFT_CONTROL_PORT=(\d+)", open(log, errors="replace").read())
        if m: return proc, int(m.group(1))
    proc.kill(); raise RuntimeError(f"{exe}: no control port in {log}")
