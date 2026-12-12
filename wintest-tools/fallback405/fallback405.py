"""#405 renderer-fallback harness (TEST ONLY, Windows). Python 3 standard library only.
Adapted from the earlier glow405.py; the run steps are unchanged, the renderer cases are new.

One run = one case: launch SoundCraft with a fresh config dir, time the first answered control call, take
dark/light screenshots, measure idle CPU in front / covered / minimized, list the process's windows and loaded GL/D3D
modules, then (unless --no-ime) the automated input-language test: a track-rename field focused, 20x Win+Space and
10x Alt+Shift via SendInput with typing in between, while a monitor thread logs every second the main thread's HKL,
IsHungAppWindow, a control round trip and the CPU.

    python fallback405.py run     --exe sc.exe --renderer CASE --out DIR [--no-ime] [--tag NAME]
    python fallback405.py starts  --exe sc.exe --out DIR [--n 5]   (start cost: N starts, first answered control call)
    python fallback405.py diff    A.png B.png [--out diff.png]
    python fallback405.py summary RESULTS_DIR

CASE: auto (no variable), diagcpu (SOUNDCRAFT_DIAG_ADAPTER=cpu), glfail (diagcpu + SOUNDCRAFT_DIAG_GL_FAIL=1),
envdx12 (WGPU_BACKEND=dx12), envgl (WGPU_BACKEND=gl).
"""
import argparse, ctypes, ctypes.wintypes as wt, json, os, re, socket, struct, subprocess, sys, threading, time, zlib

HERE = os.path.dirname(os.path.abspath(__file__))

# ---------------------------------------------------------------- control port
class SC:
    def __init__(self, port, timeout=30):
        self.s = socket.create_connection(("127.0.0.1", port), timeout=timeout)
        self.f = self.s.makefile("rwb")
        self.n = 0

    def call(self, method, params=None):
        self.n += 1
        self.f.write((json.dumps({"id": self.n, "method": method, "params": params or {}}) + "\n").encode())
        self.f.flush()
        return json.loads(self.f.readline().decode())

    def ex(self, command, params=None):
        return self.call("engine.execute", {"command": command, "params": params or {}})

    def result(self, method, params=None):
        r = self.call(method, params)
        return r.get("result", r)


class Log:
    def __init__(self, path):
        self.f = open(path, "a", encoding="utf-8")

    def __call__(self, *a):
        s = time.strftime("%H:%M:%S ") + " ".join(x if isinstance(x, str) else json.dumps(x, default=str) for x in a)
        print(s, flush=True)
        self.f.write(s + "\n")
        self.f.flush()


# ---------------------------------------------------------------- Win32
if os.name == "nt":
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    psapi = ctypes.WinDLL("psapi", use_last_error=True)
    WNDENUMPROC = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    user32.GetWindowThreadProcessId.restype = wt.DWORD
    user32.GetWindowThreadProcessId.argtypes = [wt.HWND, ctypes.POINTER(wt.DWORD)]
    user32.GetKeyboardLayout.restype = ctypes.c_void_p
    user32.GetKeyboardLayout.argtypes = [wt.DWORD]
    user32.IsHungAppWindow.argtypes = [wt.HWND]
    user32.FindWindowExW.restype = wt.HWND
    user32.FindWindowExW.argtypes = [wt.HWND, wt.HWND, wt.LPCWSTR, wt.LPCWSTR]
    kernel32.OpenProcess.restype = wt.HANDLE
    HWND_MESSAGE = wt.HWND(-3)

    class KEYBDINPUT(ctypes.Structure):
        _fields_ = [("wVk", wt.WORD), ("wScan", wt.WORD), ("dwFlags", wt.DWORD), ("time", wt.DWORD),
                    ("dwExtraInfo", ctypes.c_size_t)]

    class MOUSEINPUT(ctypes.Structure):
        _fields_ = [("dx", wt.LONG), ("dy", wt.LONG), ("mouseData", wt.DWORD), ("dwFlags", wt.DWORD),
                    ("time", wt.DWORD), ("dwExtraInfo", ctypes.c_size_t)]

    class _U(ctypes.Union):
        _fields_ = [("ki", KEYBDINPUT), ("mi", MOUSEINPUT)]

    class INPUT(ctypes.Structure):
        _fields_ = [("type", wt.DWORD), ("u", _U)]

    def _key(vk, up=False):
        i = INPUT(type=1)
        i.u.ki = KEYBDINPUT(vk, 0, 0x0002 if up else 0, 0, 0)
        return i

    def send_keys(seq):
        """seq: list of (vk, up)."""
        arr = (INPUT * len(seq))(*[_key(vk, up) for vk, up in seq])
        n = user32.SendInput(len(seq), arr, ctypes.sizeof(INPUT))
        return n == len(seq)

VK_LWIN, VK_SPACE, VK_LMENU, VK_LSHIFT, VK_MENU = 0x5B, 0x20, 0xA4, 0xA0, 0x12


def win_space():
    return send_keys([(VK_LWIN, False), (VK_SPACE, False), (VK_SPACE, True), (VK_LWIN, True)])


def alt_shift():
    return send_keys([(VK_LMENU, False), (VK_LSHIFT, False), (VK_LSHIFT, True), (VK_LMENU, True)])


def type_vk(text):
    """Type lowercase letters/digits as virtual keys (goes through the active IME, unlike KEYEVENTF_UNICODE)."""
    seq = []
    for ch in text:
        vk = ord(ch.upper())
        seq += [(vk, False), (vk, True)]
    return send_keys(seq)


def windows_of(pid):
    """All top-level and message-only windows of pid: (hwnd, tid, class, title, visible)."""
    out = []

    def add(h):
        p = wt.DWORD()
        tid = user32.GetWindowThreadProcessId(h, ctypes.byref(p))
        if p.value != pid:
            return
        cls = ctypes.create_unicode_buffer(256); user32.GetClassNameW(h, cls, 256)
        ttl = ctypes.create_unicode_buffer(256); user32.GetWindowTextW(h, ttl, 256)
        out.append({"hwnd": int(h or 0), "tid": tid, "class": cls.value, "title": ttl.value,
                    "visible": bool(user32.IsWindowVisible(h)), "message_only": False})

    cb = WNDENUMPROC(lambda h, l: (add(h), True)[1])
    user32.EnumWindows(cb, 0)
    h = None
    while True:
        h = user32.FindWindowExW(HWND_MESSAGE, h, None, None)
        if not h:
            break
        before = len(out); add(h)
        if len(out) > before:
            out[-1]["message_only"] = True
    return out


def main_window(pid):
    for w in windows_of(pid):
        if w["visible"] and w["title"] and not w["message_only"]:
            return w
    return None


def process_modules(pid):
    h = kernel32.OpenProcess(0x0410, False, pid)  # QUERY_INFORMATION | VM_READ
    if not h:
        return []
    try:
        arr = (ctypes.c_void_p * 2048)(); needed = wt.DWORD()
        psapi.EnumProcessModulesEx(h, arr, ctypes.sizeof(arr), ctypes.byref(needed), 3)
        names = []
        for i in range(needed.value // ctypes.sizeof(ctypes.c_void_p)):
            b = ctypes.create_unicode_buffer(260)
            psapi.GetModuleBaseNameW(h, ctypes.c_void_p(arr[i]), b, 260)
            names.append(b.value.lower())
        return names
    finally:
        kernel32.CloseHandle(h)


def cpu_seconds(pid):
    h = kernel32.OpenProcess(0x1000, False, pid)  # QUERY_LIMITED_INFORMATION
    if not h:
        return None
    try:
        c, e, k, u = wt.FILETIME(), wt.FILETIME(), wt.FILETIME(), wt.FILETIME()
        kernel32.GetProcessTimes(h, ctypes.byref(c), ctypes.byref(e), ctypes.byref(k), ctypes.byref(u))
        ft = lambda f: (f.dwHighDateTime << 32 | f.dwLowDateTime) / 1e7
        return ft(k) + ft(u)
    finally:
        kernel32.CloseHandle(h)


def foreground(hwnd):
    """Bring hwnd to the front: restore, the Alt tap that lifts the foreground lock, then SetForegroundWindow."""
    user32.ShowWindow(hwnd, 9)  # SW_RESTORE
    send_keys([(VK_MENU, False), (VK_MENU, True)])
    user32.SetForegroundWindow(hwnd)
    time.sleep(0.5)
    return user32.GetForegroundWindow() == hwnd


def park_cursor():
    user32.SetCursorPos(2, 2)


def idle_cpu(pid, settle=20, samples=15):
    time.sleep(settle)
    n = os.cpu_count()
    s = []
    for _ in range(samples):
        a = cpu_seconds(pid); time.sleep(1); b = cpu_seconds(pid)
        s.append((b - a) / n * 100)
    return round(sum(s) / len(s), 3), [round(x, 3) for x in s]


# ---------------------------------------------------------------- PNG (stdlib only)
def png_read(path):
    data = open(path, "rb").read()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", path
    pos, idat, w = 8, b"", 0
    while pos < len(data):
        ln, typ = struct.unpack(">I4s", data[pos:pos + 8]); body = data[pos + 8:pos + 8 + ln]; pos += 12 + ln
        if typ == b"IHDR":
            w, h, depth, ctype, _, _, inter = struct.unpack(">IIBBBBB", body)
            assert depth == 8 and ctype in (2, 6) and inter == 0, (depth, ctype, inter)
            bpp = 4 if ctype == 6 else 3
        elif typ == b"IDAT":
            idat += body
    raw = zlib.decompress(idat); stride = w * bpp
    rows, prev = [], bytearray(stride)
    for y in range(h):
        f = raw[y * (stride + 1)]; line = bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0; b = prev[x]; c = prev[x - bpp] if x >= bpp else 0
            if f == 1: line[x] = (line[x] + a) & 255
            elif f == 2: line[x] = (line[x] + b) & 255
            elif f == 3: line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c; pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(bytes(line)); prev = line
    return w, h, bpp, rows


def png_write(path, w, h, rows_rgb):
    raw = b"".join(b"\x00" + r for r in rows_rgb)
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                           + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))


def png_diff(a, b, out=None):
    wa, ha, ba, ra = png_read(a); wb, hb, bb, rb = png_read(b)
    if (wa, ha) != (wb, hb):
        return {"size_a": [wa, ha], "size_b": [wb, hb], "comparable": False}
    total, any_, over8, maxd = wa * ha, 0, 0, 0
    bbox = [wa, ha, -1, -1]; img = []
    for y in range(ha):
        la, lb = ra[y], rb[y]; o = bytearray(wa * 3)
        for x in range(wa):
            d = max(abs(la[x * ba + c] - lb[x * bb + c]) for c in range(3))
            if d:
                any_ += 1; maxd = max(maxd, d)
                if d > 8: over8 += 1
                bbox = [min(bbox[0], x), min(bbox[1], y), max(bbox[2], x), max(bbox[3], y)]
                o[x * 3] = 255; o[x * 3 + 1] = o[x * 3 + 2] = 0
            else:
                g = la[x * ba] // 4; o[x * 3] = o[x * 3 + 1] = o[x * 3 + 2] = g
        img.append(bytes(o))
    if out and any_:
        png_write(out, wa, ha, img)
    return {"comparable": True, "size": [wa, ha], "pixels": total, "differ": any_, "differ_gt8": over8,
            "max_channel_delta": maxd, "bbox": bbox if any_ else None}


# ---------------------------------------------------------------- one run
RENDERER_ENV = {"auto": {}, "diagcpu": {"SOUNDCRAFT_DIAG_ADAPTER": "cpu"},
                "glfail": {"SOUNDCRAFT_DIAG_ADAPTER": "cpu", "SOUNDCRAFT_DIAG_GL_FAIL": "1"},
                "envdx12": {"WGPU_BACKEND": "dx12"}, "envgl": {"WGPU_BACKEND": "gl"}}


def launch(exe, renderer, rundir, log):
    os.makedirs(rundir, exist_ok=True)
    cfg = os.path.join(rundir, "cfg")
    if os.path.exists(cfg) and os.listdir(cfg):
        raise SystemExit(f"config dir {cfg} is not empty; use a new --out")
    env = dict(os.environ)
    for k in ("SOUNDCRAFT_RENDERER", "WGPU_BACKEND", "WGPU_DX12_COMPILER", "SOUNDCRAFT_DIAG_ADAPTER",
              "SOUNDCRAFT_DIAG_GL_FAIL", "SOUNDCRAFT_DIAG_FRAMES"):
        env.pop(k, None)
    proxy = "http://127.0.0.1:9"
    env.update(SOUNDCRAFT_CONFIG_DIR=cfg, RUST_LOG="info", HTTPS_PROXY=proxy, HTTP_PROXY=proxy,
               ALL_PROXY=proxy, **RENDERER_ENV[renderer])
    applog = os.path.join(rundir, "app.log")
    t0 = time.perf_counter()
    proc = subprocess.Popen([exe, "--control", "0"], stdout=open(applog, "w"), stderr=subprocess.STDOUT, env=env)
    port, t_window = None, None
    while time.perf_counter() - t0 < 60:
        if proc.poll() is not None:
            raise SystemExit(f"SoundCraft exited with {proc.returncode} during startup; see {applog}")
        if t_window is None and main_window(proc.pid):
            t_window = time.perf_counter() - t0
        m = re.search(r"SOUNDCRAFT_CONTROL_PORT=(\d+)", open(applog, errors="replace").read())
        if m and port is None:
            port = int(m.group(1))
        if port:
            try:
                sc = SC(port)
                sc.call("ui.inspect")
                t_answer = time.perf_counter() - t0
                break
            except OSError:
                pass
        time.sleep(0.02)
    else:
        proc.kill(); raise SystemExit("no answered control call within 60 s")
    while t_window is None and time.perf_counter() - t0 < 30:
        if main_window(proc.pid):
            t_window = time.perf_counter() - t0
        time.sleep(0.02)
    log("startup", {"renderer": renderer, "first_answered_control_call_ms": round(t_answer * 1000),
                    "window_visible_ms": round(t_window * 1000) if t_window else None})
    return proc, sc, round(t_answer * 1000)


def log_files(rundir):
    """app.log (stdout) plus every *.log under the run's config dir."""
    out = [os.path.join(rundir, "app.log")]
    for root, _, files in os.walk(os.path.join(rundir, "cfg")):
        out += [os.path.join(root, f) for f in files if f.endswith(".log")]
    return [p for p in out if os.path.exists(p)]


def renderer_lines(rundir):
    pats = ("Windows graphics", "DIAG_405", "Software rasterizer", "adapter", "Exiting because of error")
    out = []
    for p in log_files(rundir):
        for ln in open(p, encoding="utf-8", errors="replace"):
            if any(s in ln for s in pats):
                out.append(ln.rstrip())
    return out


def problem_lines(rundir):
    out = []
    for p in log_files(rundir):
        out += [ln.rstrip() for ln in open(p, encoding="utf-8", errors="replace")
                if re.search(r"\b(ERROR|WARN|panicked)\b", ln)]
    return out


def find_rename_field(sc, hwnd, log):
    """Create a track, double-click its name plate (injected egui clicks) until the rename dialog opens."""
    sc.ex("track.new", {})
    time.sleep(0.8)
    ins = sc.result("ui.inspect")
    rows = (ins.get("edit_layout") or {}).get("rows") or []
    timeline = (ins.get("edit_layout") or {}).get("timeline") or [0, 0, 0, 0]
    if not rows:
        log("rename: no track row in edit_layout", ins.get("edit_layout")); return False
    _, r = rows[0]
    # rows = [edit area left, top, timeline right, bottom]; the name plate is the header's top line, about 65 points
    # right of the left edge (measured on the Mac at this head: left 170, name plate centre 235, top + 8).
    y = r[1] + 9
    for x in [r[0] + d for d in (65, 55, 75, 45, 85)]:
        sc.call("ui.click", {"x": x, "y": y, "count": 2})
        time.sleep(0.4)
        if sc.result("ui.inspect").get("dialog") == "rename_track":
            log("rename: dialog open via double-click at", [x, y]); return True
        sc.call("ui.key", {"key": "Escape"}); time.sleep(0.2)
    log("rename: dialog did not open; rows", rows, "timeline", timeline)
    return False


def ime_test(proc, sc, hwnd, main_tid, rundir, log, ws_count=20, as_count=10, gap=1.5):
    port = sc.s.getpeername()[1]
    mon_sc = SC(port, timeout=10)
    rows, stop = [], threading.Event()
    n = os.cpu_count()

    def monitor():
        last_cpu = cpu_seconds(proc.pid)
        while not stop.is_set():
            t = time.time()
            hkl = user32.GetKeyboardLayout(main_tid) or 0
            hung = bool(user32.IsHungAppWindow(hwnd))
            try:
                a = time.perf_counter(); mon_sc.call("ui.inspect"); rt = round((time.perf_counter() - a) * 1000, 1)
            except Exception as e:  # a timeout here is the hang signal
                rt = f"FAIL {e}"
            c = cpu_seconds(proc.pid)
            cpu = round((c - last_cpu) / n * 100, 2) if c is not None and last_cpu is not None else None
            last_cpu = c
            rows.append({"t": round(t, 2), "hkl": hex(hkl & 0xffffffff), "hung": hung, "rt_ms": rt, "cpu": cpu,
                         "alive": proc.poll() is None})
            stop.wait(max(0.0, 1.0 - (time.time() - t)))

    th = threading.Thread(target=monitor, daemon=True); th.start()
    actions = []
    letters = ["su3", "ji3", "abc", "cl3", "hk4"]
    for i in range(ws_count + as_count):
        if user32.GetForegroundWindow() != hwnd and not foreground(hwnd):
            actions.append({"i": i, "warn": "not foreground"})
        kind = "win+space" if i < ws_count else "alt+shift"
        ok = win_space() if kind == "win+space" else alt_shift()
        time.sleep(gap / 2)
        typed = letters[i % len(letters)]
        type_vk(typed)
        actions.append({"i": i, "t": round(time.time(), 2), "switch": kind, "sent": ok, "typed": typed})
        time.sleep(gap / 2)
    time.sleep(5)
    stop.set(); th.join(5)
    send_keys([(0x1B, False), (0x1B, True)])  # Escape: leave any composition
    hkls = [r["hkl"] for r in rows]
    changes = sum(1 for a, b in zip(hkls, hkls[1:]) if a != b)
    rts = [r["rt_ms"] for r in rows if isinstance(r["rt_ms"], float)]
    res = {"switches_sent": len(actions), "hkl_values": sorted(set(hkls)), "hkl_changes_seen": changes,
           "hung_samples": sum(r["hung"] for r in rows), "rt_fail": sum(not isinstance(r["rt_ms"], float) for r in rows),
           "rt_max_ms": max(rts) if rts else None, "rt_median_ms": sorted(rts)[len(rts) // 2] if rts else None,
           "cpu_mean": round(sum(r["cpu"] for r in rows if r["cpu"] is not None) / max(1, len(rows)), 2),
           "alive": proc.poll() is None, "samples": len(rows)}
    json.dump({"summary": res, "actions": actions, "rows": rows}, open(os.path.join(rundir, "ime.json"), "w"), indent=1)
    log("ime", res)
    return res


def event_1002(since_epoch):
    start = time.strftime("%Y-%m-%dT%H:%M:%S", time.localtime(since_epoch))
    ps = (f"Get-WinEvent -FilterHashtable @{{LogName='Application'; Id=1002; StartTime=[datetime]'{start}'}} "
          "-ErrorAction SilentlyContinue | Select-Object TimeCreated,Message | Format-List | Out-String -Width 300")
    r = subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True)
    return r.stdout.strip()


def run(args):
    rundir = os.path.abspath(args.out); os.makedirs(rundir, exist_ok=True)
    log = Log(os.path.join(rundir, "steps.txt"))
    t_start = time.time()
    proc, sc, startup_ms = launch(args.exe, args.renderer, rundir, log)
    res = {"renderer": args.renderer, "tag": args.tag, "startup_first_answer_ms": startup_ms}
    try:
        time.sleep(2)
        mw = main_window(proc.pid)
        hwnd, main_tid = mw["hwnd"], mw["tid"]
        res["renderer_lines"] = renderer_lines(rundir)
        log("renderer lines", res["renderer_lines"])
        insp = sc.result("ui.inspect")
        res["window_size"] = insp.get("window_size")
        res["status_at_start"] = insp.get("status")
        log("status at start", res["status_at_start"])
        # Screenshots (front, cursor parked outside).
        foreground(hwnd); park_cursor()
        for mode in ("dark", "light"):
            sc.ex("ui.theme", {"mode": mode}); time.sleep(1.5)
            p = os.path.join(rundir, f"shot-{mode}.png")
            log("screenshot", mode, sc.call("ui.screenshot", {"path": p}).get("result"))
        sc.ex("ui.theme", {"mode": "dark"})
        # Windows and modules.
        res["windows"] = windows_of(proc.pid)
        res["main_thread"] = main_tid
        res["helper_thread_windows"] = [w for w in res["windows"] if w["tid"] != main_tid]
        mods = process_modules(proc.pid)
        res["modules"] = sorted(m for m in mods if re.match(r"(opengl32|nvogl|ig[0-9a-z]*icd|atio|d3d1[12]|dxgi|d3d12core|"
                                                            r"dxil|d3dcompiler|vulkan|nvwgf|nvldumd|igd10|igd12)", m))
        log("windows", res["windows"]); log("modules", res["modules"])
        # Idle CPU: front, covered, minimized.
        foreground(hwnd); park_cursor()
        res["cpu_front"] = idle_cpu(proc.pid); log("cpu front", res["cpu_front"])
        cover = subprocess.Popen([sys.executable, "-c",
                                  "import tkinter as t; r=t.Tk(); r.title('cover405'); r.state('zoomed'); "
                                  "r.after(300, lambda: (r.lift(), r.focus_force())); r.mainloop()"])
        time.sleep(2)
        res["covered_foreground_is_soundcraft"] = user32.GetForegroundWindow() == hwnd
        res["cpu_covered"] = idle_cpu(proc.pid); log("cpu covered", res["cpu_covered"])
        cover.terminate()
        user32.ShowWindow(hwnd, 6)  # SW_MINIMIZE
        res["cpu_minimized"] = idle_cpu(proc.pid); log("cpu minimized", res["cpu_minimized"])
        foreground(hwnd); time.sleep(1)
        if not args.no_ime:
            if find_rename_field(sc, hwnd, log):
                foreground(hwnd)
                res["ime"] = ime_test(proc, sc, hwnd, main_tid, rundir, log)
                res["windows_after_ime"] = windows_of(proc.pid)
            else:
                res["ime"] = {"error": "rename field not opened"}
        res["alive_at_end"] = proc.poll() is None
    finally:
        try:
            sc.call("app.quit")
            proc.wait(timeout=10)
        except Exception:
            proc.kill()
        res["exit_code"] = proc.poll()
        res["problem_lines"] = problem_lines(rundir)
        res["event_1002"] = event_1002(t_start)
        json.dump(res, open(os.path.join(rundir, "result.json"), "w"), indent=1, default=str)
        log("result", {k: v for k, v in res.items() if k not in ("windows", "windows_after_ime", "renderer_lines")})


def starts(args):
    """N starts in a row (fresh config each): first answered control call and the logged adapter-check time."""
    out = os.path.abspath(args.out); os.makedirs(out, exist_ok=True)
    log = Log(os.path.join(out, "steps.txt"))
    rows = []
    for i in range(args.n):
        rundir = os.path.join(out, f"start-{i + 1}")
        proc, sc, ms = launch(args.exe, "auto", rundir, log)
        time.sleep(1)
        lines = renderer_lines(rundir)
        m = next((re.search(r"adapter check: (\d+) ms", ln) for ln in lines if "adapter check:" in ln), None)
        rows.append({"start": i + 1, "first_answer_ms": ms, "check_ms": int(m.group(1)) if m else None})
        try:
            sc.call("app.quit"); proc.wait(timeout=10)
        except Exception:
            proc.kill()
        time.sleep(3)
    ms = sorted(r["first_answer_ms"] for r in rows)
    ck = sorted(r["check_ms"] for r in rows if r["check_ms"] is not None)
    res = {"exe": args.exe, "runs": rows, "median_first_answer_ms": ms[len(ms) // 2],
           "median_check_ms": ck[len(ck) // 2] if ck else None}
    json.dump(res, open(os.path.join(out, "starts.json"), "w"), indent=1)
    log("starts", res)


def summary(args):
    rows = []
    for d in sorted(os.listdir(args.dir)):
        p = os.path.join(args.dir, d, "result.json")
        if os.path.exists(p):
            r = json.load(open(p)); ime = r.get("ime") or {}
            rows.append([d, r["renderer"], r["startup_first_answer_ms"], (r.get("cpu_front") or [None])[0],
                         (r.get("cpu_covered") or [None])[0], (r.get("cpu_minimized") or [None])[0],
                         len(r.get("helper_thread_windows", [])), ime.get("hkl_changes_seen"), ime.get("hung_samples"),
                         ime.get("rt_max_ms"), bool(r.get("event_1002")), len(r.get("problem_lines", [])),
                         (r.get("status_at_start") or "")[:60]])
    hdr = ["run", "renderer", "startup ms", "front %", "covered %", "min %", "helper-thread windows",
           "HKL changes", "hung", "rt max ms", "Event 1002", "WARN/ERROR lines", "status at start"]
    print("| " + " | ".join(hdr) + " |\n|" + "---|" * len(hdr))
    for r in rows:
        print("| " + " | ".join(str(x) for x in r) + " |")


if __name__ == "__main__":
    ap = argparse.ArgumentParser(); sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("run"); a.add_argument("--exe", required=True); a.add_argument("--renderer", required=True,
                                                                                   choices=list(RENDERER_ENV))
    a.add_argument("--out", required=True); a.add_argument("--tag", default=""); a.add_argument("--no-ime", action="store_true")
    st = sub.add_parser("starts"); st.add_argument("--exe", required=True); st.add_argument("--out", required=True)
    st.add_argument("--n", type=int, default=5)
    d = sub.add_parser("diff"); d.add_argument("a"); d.add_argument("b"); d.add_argument("--out")
    s = sub.add_parser("summary"); s.add_argument("dir")
    args = ap.parse_args()
    if args.cmd == "run":
        run(args)
    elif args.cmd == "starts":
        starts(args)
    elif args.cmd == "diff":
        print(json.dumps(png_diff(args.a, args.b, args.out)))
    else:
        summary(args)
