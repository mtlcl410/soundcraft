"""#1686 capture harness (Windows, Model Mixer ASIO). One invocation = one stream open = six takes.

Rebuilt from the 11-21 run_buffer.py / launch.py / exact_chorus.py (archived on the fork branch
wip/1669-stop-extra-f8, handoff/experiments/g11-hardware/chorus-direct-asio*). It:
1. launches the test build with SC_TEST_MAIN_AT=8 (main mix on ASIO 9/10), SC_OUTPUT_WITNESS and
   SC_ASIO_WITNESS (input 11/12 = MAIN USB) and a private settings folder;
2. opens the S-MU2000 project (--project) or builds a session around the fallback WAV (--wav);
3. selects Model Mixer ASIO for output and input at 44.1 kHz / 256 and turns on Clock follow from
   the UM-ONE (coast on loss);
4. checks that BOTH witnesses run at exactly --buf frames per callback (else stops: actual.json);
5. runs exact-a (SPP 64), late-a (65), exact-b, exact-c, late-b (65), exact-d, each: SPP, 0.5 s,
   Continue, 144 Clocks at 120 BPM, Stop, sent to the Model 12 USB MIDI port (-> DIN OUT -> UM-ONE);
6. writes <take>-out.wav / <take>-in.wav (16-bit, 44.1 kHz, the 11-21 format) and <take>.json with
   the callback serial gaps, sizes, intervals and crash counts; keeps the raw .bin witnesses.

stdlib + numpy only. MIDI output goes through winmm via ctypes; the independent UM-ONE capture of
11-21 is done only when python-rtmidi is importable (optional).

    python run_1686.py --exe <soundcraft.exe> --out <results dir> --open open1 (--project <.scraft> | --wav <wav>)
        [--crash <crash.wav>] [--buf 256] [--plugins <dir with plugins/ and roms/>]
"""
import argparse
import ctypes
import json
import os
import socket
import subprocess
import sys
import time
import wave
from pathlib import Path

import numpy as np

RATE = 44100
REC = np.dtype([("ns", "<u8"), ("adc", "<u8"), ("serial", "<u8"), ("size", "<u8"), ("samples", "<f4", (256, 2))])
TAKES = [("exact-a", 64), ("late-a", 65), ("exact-b", 64), ("exact-c", 64), ("late-b", 65), ("exact-d", 64)]


# ------------------------------------------------------------------ control port

def rpc(port, method, params, timeout=20):
    with socket.create_connection(("127.0.0.1", port), timeout=timeout) as s:
        s.sendall(json.dumps(dict(id=1, method=method, params=params)).encode() + b"\n")
        r = json.loads(s.makefile("rb").readline())
    if not r.get("ok"):
        raise ValueError(r)
    return r["result"]


def cmd(port, command, **params):
    return rpc(port, "engine.execute", dict(command=command, params=params))


# ------------------------------------------------------------------ winmm MIDI out

class MidiOut:
    class CAPS(ctypes.Structure):
        _fields_ = [("wMid", ctypes.c_ushort), ("wPid", ctypes.c_ushort), ("vDriverVersion", ctypes.c_uint),
                    ("szPname", ctypes.c_wchar * 32), ("wTechnology", ctypes.c_ushort), ("wVoices", ctypes.c_ushort),
                    ("wNotes", ctypes.c_ushort), ("wChannelMask", ctypes.c_ushort), ("dwSupport", ctypes.c_uint)]

    @classmethod
    def names(cls):
        mm = ctypes.windll.winmm
        out = []
        for i in range(mm.midiOutGetNumDevs()):
            c = cls.CAPS()
            if mm.midiOutGetDevCapsW(i, ctypes.byref(c), ctypes.sizeof(c)) == 0:
                out.append(c.szPname)
        return out

    def __init__(self, want):
        self.mm = ctypes.windll.winmm
        names = self.names()
        hits = [i for i, n in enumerate(names) if n == want or n.rsplit(" ", 1)[0] == want]
        if len(hits) != 1:
            raise SystemExit(f"MIDI output {want!r}: found {len(hits)} in {names}")
        self.name = names[hits[0]]
        self.h = ctypes.c_void_p()
        rc = self.mm.midiOutOpen(ctypes.byref(self.h), hits[0], None, None, 0)
        if rc:
            raise SystemExit(f"midiOutOpen({self.name}) failed: {rc}")

    def send(self, *b):
        word = b[0] | (b[1] << 8 if len(b) > 1 else 0) | (b[2] << 16 if len(b) > 2 else 0)
        rc = self.mm.midiOutShortMsg(self.h, word)
        if rc:
            raise RuntimeError(f"midiOutShortMsg {b}: {rc}")

    def close(self):
        self.mm.midiOutReset(self.h)
        self.mm.midiOutClose(self.h)


class Capture:
    """Optional independent capture of the UM-ONE (python-rtmidi), as on 11-21."""

    def __init__(self, prefix):
        self.events, self.mi, self.note = [], None, None
        try:
            import rtmidi  # noqa: PLC0415
        except ImportError:
            self.note = "python-rtmidi not installed: no independent UM-ONE capture"
            return
        try:
            mi = rtmidi.MidiIn()
            mi.ignore_types(sysex=True, timing=False, active_sense=True)
            mi.open_port(next(i for i, p in enumerate(mi.get_ports()) if p.startswith(prefix)))
            mi.set_callback(lambda ev, _: self.events.append((time.perf_counter(), list(ev[0]))) if ev[0] and ev[0][0] in (242, 248, 250, 251, 252) else None)
            self.mi = mi
        except Exception as e:  # noqa: BLE001 - the capture is optional; record why it is off
            self.note = f"UM-ONE capture not opened: {e!r}"

    def close(self):
        if self.mi:
            self.mi.close_port()


# ------------------------------------------------------------------ witnesses

def read_bin(path):
    n = path.stat().st_size // REC.itemsize
    return np.fromfile(path, dtype=REC, count=n)


def blocks(path, begin, end):
    a = read_bin(path)
    return a[(a["ns"] >= begin) & (a["ns"] <= end)]


def write_wav(path, a, buf):
    z = a["samples"][:, :buf, :].reshape(-1, 2)
    with wave.open(str(path), "wb") as w:
        w.setparams((2, 2, RATE, 0, "NONE", ""))
        w.writeframes((np.clip(z, -1, 0.999969) * 32768).astype("<i2").tobytes())  # as on 11-21
    return z


def mono_template(path, ms=50):
    with wave.open(str(path)) as w:
        rate, ch = w.getframerate(), w.getnchannels()
        x = np.frombuffer(w.readframes(w.getnframes()), "<i2").astype(float).reshape(-1, ch).mean(1)
    start = int(np.flatnonzero(np.abs(x) > 0.02 * np.abs(x).max())[0])
    x = x[start:start + int(ms / 1000 * rate)]
    return np.interp(np.arange(0, len(x) - 1, rate / RATE), np.arange(len(x)), x)


def crashes(sig, template, threshold=0.9):
    """Crash attacks: normalised cross-correlation with the template above 0.9, grouped by 0.1 s."""
    m = len(template)
    if len(sig) <= m:
        return 0, 0.0
    t = (template - template.mean()) / (np.linalg.norm(template - template.mean()) + 1e-9)
    n = 1 << (len(sig) + m).bit_length()
    num = np.fft.irfft(np.fft.rfft(sig, n) * np.conj(np.fft.rfft(t, n)), n)[: len(sig) - m + 1]
    c = np.concatenate([[0], np.cumsum(sig)])
    c2 = np.concatenate([[0], np.cumsum(sig * sig)])
    s1, s2 = c[m:] - c[:-m], c2[m:] - c2[:-m]
    den = np.sqrt(np.maximum(s2 - s1 * s1 / m, 1e-9))
    score = num / den
    hits = np.flatnonzero(score > threshold)
    groups = np.split(hits, np.flatnonzero(np.diff(hits) > 0.1 * RATE) + 1) if hits.size else []
    return len(groups), round(float(score.max()), 4)


def summary(a, buf):
    ns = a["ns"].astype(np.int64)
    iv = np.diff(ns) / 1e6 if len(ns) > 1 else np.array([0.0])
    return dict(count=int(len(a)), serial_gaps=int(np.count_nonzero(np.diff(a["serial"].astype(np.int64)) != 1)),
                sizes=sorted({int(s) for s in a["size"]}), max_interval_ms=round(float(iv.max()), 3),
                expected_interval_ms=round(buf / RATE * 1000, 3), adc_ns=sorted({int(v) for v in a["adc"]})[:4],
                first_ns=int(ns[0]) if len(ns) else None)


# ------------------------------------------------------------------ run

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--open", required=True, help="name of this stream open, e.g. open1")
    g = ap.add_mutually_exclusive_group(required=True)
    g.add_argument("--project")
    g.add_argument("--wav")
    ap.add_argument("--crash", help="crash.wav for the crash count")
    ap.add_argument("--buf", type=int, default=256)
    ap.add_argument("--device", default="Model Mixer ASIO")
    ap.add_argument("--midi-out", default="Model 12 MIDI")
    ap.add_argument("--clock-in", default="UM-ONE")
    ap.add_argument("--plugins", help="S-MU2000 folder (has plugins\\ and roms\\)")
    a = ap.parse_args()
    assert a.buf in (64, 128, 256)

    case = Path(a.out) / a.open
    case.mkdir(parents=True, exist_ok=False)
    log = open(case / "run.log", "w", encoding="utf-8")

    def say(*x):
        line = " ".join(str(v) for v in x)
        print(line, flush=True)
        log.write(line + "\n")
        log.flush()

    exe = Path(a.exe)
    say("exe", exe, "sha256", __import__("hashlib").file_digest(exe.open("rb"), "sha256").hexdigest())
    say("MIDI outputs", MidiOut.names())
    env = dict(os.environ, SOUNDCRAFT_NO_PREFS="1", SOUNDCRAFT_CONFIG_DIR=str(case / "private-settings"),
               SC_TEST_MAIN_AT="8", SC_OUTPUT_WITNESS=str(case / "out.bin"), SC_ASIO_WITNESS=str(case / "in.bin"), RUST_LOG="info")
    if a.plugins:
        p = Path(a.plugins)
        env.update(VST3_PATH=str(p / "plugins"), CLAP_PATH=str(p / "plugins"), S_MU2000_ROMS=str(p / "roms"))
    (case / "private-settings").mkdir()
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    args = [str(exe), "--control", str(port)] + ([a.project] if a.project else [])
    with (case / "desktop.log").open("wb") as dlog:
        proc = subprocess.Popen(args, cwd=str(Path(a.project).parent if a.project else case), env=env,
                                stdin=subprocess.DEVNULL, stdout=dlog, stderr=dlog)
    winmm = ctypes.windll.winmm
    winmm.timeBeginPeriod(1)
    try:
        for _ in range(240):
            if proc.poll() is not None:
                raise SystemExit("SoundCraft exited: see desktop.log")
            try:
                cmd(port, "transport.status")
                break
            except (OSError, ValueError):
                time.sleep(0.25)
        else:
            raise SystemExit("control port timed out")
        if a.wav:
            say("session.new", cmd(port, "session.new", name="1686 fallback accompaniment", sample_rate=48000))
            say("import", cmd(port, "file.import_audio", path=str(Path(a.wav).resolve()), at=0))
            try:
                say("save", cmd(port, "session.save_as", path=str(case / "fallback-session")))
            except ValueError as e:
                say("save_as refused (not needed for the run):", e)
        insp = cmd(port, "session.inspect")
        say("session", json.dumps({k: insp.get(k) for k in ("name", "sample_rate", "tempo", "meter", "tracks") if k in insp})[:600])
        setup = cmd(port, "ui.audio_device", system="ASIO", output=a.device, input=a.device, sample_rate=RATE, buffer_size=a.buf)
        say("audio", json.dumps(setup))
        dev = setup.get("device", {})
        if dev.get("name") != a.device or dev.get("silent") or dev.get("channels", 0) < 10 or dev.get("sample_rate") != RATE:
            raise SystemExit("output did not open as Model Mixer ASIO, 44.1 kHz, >= 10 channels: see run.log")
        say("clock follow", cmd(port, "setup.midi_clock_follow", input=a.clock_in, enabled=True, loss_policy="coast"))
        time.sleep(2.0)
        actual = {}
        for k in ("in", "out"):
            f = case / f"{k}.bin"
            actual[k] = sorted({int(v) for v in read_bin(f)["size"]}) if f.exists() else []
        (case / "actual.json").write_text(json.dumps(dict(requested=a.buf, actual=actual, audio=setup), indent=1))
        say("witness block sizes", actual)
        if actual != {"in": [a.buf], "out": [a.buf]}:
            raise SystemExit(f"callbacks are not {a.buf} frames in both directions (TASCAM panel buffer?): {actual}")

        template = mono_template(Path(a.crash)) if a.crash else None
        midi = MidiOut(a.midi_out)
        say("MIDI out", midi.name)
        try:
            for name, spp in TAKES:
                take(port, midi, case, name, spp, a, template, say)
        finally:
            midi.close()
    finally:
        winmm.timeEndPeriod(1)
        try:
            cmd(port, "app.quit")
        except (OSError, ValueError):
            pass
        time.sleep(2)
        if proc.poll() is None:
            proc.terminate()
    say("done", case)


def take(port, midi, case, name, spp, a, template, say):
    st = cmd(port, "transport.status")
    assert not st["playing"], st
    cap = Capture(a.clock_in)
    begin = time.time_ns()
    ticks = []
    try:
        time.sleep(0.5)
        midi.send(0xF2, spp & 0x7F, spp >> 7)
        time.sleep(0.5)
        st = cmd(port, "transport.status")
        pos = st.get("position")
        if st["playing"] or not pos or round(pos * 8 / spp) not in (44100, 48000):
            raise SystemExit(f"{name}: SPP {spp} did not reach SoundCraft: {st}")
        midi.send(0xFB)
        origin = time.perf_counter()
        for n in range(144):
            time.sleep(max(0.0, origin + n / 48 - time.perf_counter()))
            midi.send(0xF8)
            ticks.append(time.perf_counter() - origin)
    finally:
        midi.send(0xFC)
    time.sleep(1.5)
    cap.close()
    end = time.time_ns()
    time.sleep(0.3)
    final = cmd(port, "transport.status")
    meta = dict(spp=spp, position_at_spp=pos, final=final, clock_send_ms_max_late=round(max(t - n / 48 for n, t in enumerate(ticks)) * 1000, 3),
                capture=cap.note or f"{len(cap.events)} events", capture_events=cap.events)
    for k in ("in", "out"):
        blk = blocks(case / f"{k}.bin", begin, end)
        meta[k] = summary(blk, a.buf)
        if len(blk) < 600 or meta[k]["sizes"] != [a.buf]:
            raise SystemExit(f"{name} {k}: {meta[k]}")
        z = write_wav(case / f"{name}-{k}.wav", blk, a.buf)
        if template is not None:
            meta[k]["crashes"], meta[k]["crash_ncc"] = crashes(z.mean(1) * 32768, template)
    meta["crashes"] = meta["in"].get("crashes")
    (case / f"{name}.json").write_text(json.dumps(meta, indent=1))
    say(name, "spp", spp, "blocks in/out", meta["in"]["count"], meta["out"]["count"], "serial gaps in/out", meta["in"]["serial_gaps"], meta["out"]["serial_gaps"],
        "max interval ms in/out", meta["in"]["max_interval_ms"], meta["out"]["max_interval_ms"], "crashes out/in", meta["out"].get("crashes"), meta["in"].get("crashes"),
        "final playing", final.get("playing"))


if __name__ == "__main__":
    main()
