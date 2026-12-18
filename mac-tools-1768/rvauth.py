"""Sign the control connections in when the app prints SOUNDCRAFT_CONTROL_TOKEN_FILE (newer main).
Import after maclib: patches maclib.launch to remember the token file, and maclib.SC to send `auth` first."""
import os, re, time, maclib

_orig_launch = maclib.launch
_orig_init = maclib.SC.__init__
TOKEN = {}


def launch(exe, cfg, applog):
    proc, port = _orig_launch(exe, cfg, applog)
    for _ in range(20):
        m = re.search(r"SOUNDCRAFT_CONTROL_TOKEN_FILE=(\S+)", open(applog, errors="replace").read())
        if m:
            TOKEN[port] = open(m.group(1)).read().strip()
            break
        time.sleep(0.1)
    return proc, port


def init(self, port):
    _orig_init(self, port)
    if port in TOKEN:
        r = self.call("auth", {"token": TOKEN[port]})
        if not r.get("ok", True):
            raise RuntimeError(f"auth failed: {r}")


maclib.launch = launch
maclib.SC.__init__ = init
