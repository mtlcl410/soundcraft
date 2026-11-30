"""Where does SoundCraft place a recorded take? Cross-platform (Windows, macOS, Linux), one audio
client: SoundCraft plays a test clip to Main and records it back through a loop the user provides
(an interface's internal loopback, a cable, or a virtual device such as BlackHole), then the take's
impulse position on the timeline is compared with the source's.

usage: take_place.py <control port> <out dir> <system> <output device> <input device> <input>
                     [takes=5] [record_offset=None]
  system:  "ASIO", "WASAPI", "CoreAudio", "ALSA" ... (Setup > Playback Engine's audio system)
  input:   the capture track's input as SoundCraft names it, e.g. "In 1" (first channel of the
           input device; a stereo track takes that channel and the next)
Prints, per take: the clip's start and source offset, and the impulse's error in samples
(positive = placed late). Needs numpy only."""
import json, os, socket, struct, sys, time
import numpy as np

SR = 48_000


class SC:
    def __init__(self, port):
        self.s = socket.create_connection(("127.0.0.1", port), timeout=120)
        self.f = self.s.makefile("rwb")
        self.n = 0

    def call(self, method, params):
        self.n += 1
        self.f.write((json.dumps({"id": self.n, "method": method, "params": params}) + "\n").encode())
        self.f.flush()
        return json.loads(self.f.readline().decode())

    def ex(self, command, params=None):
        r = self.call("engine.execute", {"command": command, "params": params or {}})
        if not r.get("ok", True) and "error" in r:
            raise RuntimeError(f"{command}: {r['error']}")
        return r.get("result", r)


def read_wav(path):
    """(rate, frames x channels float array) for PCM 16/24/32 and float 32 WAV/RF64."""
    b = open(path, "rb").read()
    assert b[:4] in (b"RIFF", b"RF64") and b[8:12] == b"WAVE", path
    i, fmt, data = 12, None, None
    while i + 8 <= len(b):
        cid, size = b[i:i + 4], struct.unpack("<I", b[i + 4:i + 8])[0]
        body = i + 8
        if cid == b"fmt ":
            fmt = struct.unpack("<HHIIHH", b[body:body + 16])
        elif cid == b"data":
            size = len(b) - body if size in (0, 0xFFFFFFFF) else size
            data = b[body:body + size]
        i = body + size + (size & 1)
    tag, ch, rate, _, align, bits = fmt
    if tag == 0xFFFE:  # extensible: the subformat's first two bytes are the tag
        tag = 3 if bits == 32 and b"\x03\x00\x00\x00\x00\x00\x10\x00" in b[:200] else 1
    n = len(data) // align
    if tag == 3:
        x = np.frombuffer(data[:n * align], "<f4").astype(np.float64)
    elif bits == 16:
        x = np.frombuffer(data[:n * align], "<i2") / 32768.0
    elif bits == 24:
        raw = np.frombuffer(data[:n * align], np.uint8).reshape(-1, 3)
        x = ((raw[:, 0].astype(np.int32) | raw[:, 1].astype(np.int32) << 8 | raw[:, 2].astype(np.int32) << 16) << 8 >> 8) / 8388608.0
    else:
        x = np.frombuffer(data[:n * align], "<i4") / 2147483648.0
    return rate, x.reshape(-1, ch)


def main():
    port, out = int(sys.argv[1]), os.path.abspath(sys.argv[2])
    system, outdev, indev, inp = sys.argv[3], sys.argv[4], sys.argv[5], sys.argv[6]
    takes = int(sys.argv[7]) if len(sys.argv) > 7 else 5
    offset = int(sys.argv[8]) if len(sys.argv) > 8 and sys.argv[8] != "None" else None
    os.makedirs(out, exist_ok=True)
    sc = SC(port)
    params = {"system": system, "output": outdev, "input": indev, "sample_rate": SR}
    if os.environ.get("SC_BUFFER"):
        params["buffer_size"] = int(os.environ["SC_BUFFER"])
    if offset is not None:
        params["record_offset"] = offset
    r = sc.ex("ui.audio_device", params)
    print("device:", json.dumps(r.get("device")), "record_offset:", r.get("record_offset"))
    # Test clip: impulse at 1.000 s, 1 kHz from 2 to 6 s, right channel 6 dB lower, 16-bit.
    n = 7 * SR
    x = np.zeros((n, 2))
    x[SR, :] = 0.5
    t = np.arange(2 * SR, 6 * SR)
    x[2 * SR:6 * SR, 0] = 0.25 * np.sin(2 * np.pi * 1000 * t / SR)
    x[:, 1] = x[:, 0] * 0.5
    src = os.path.join(out, "source.wav")
    import wave
    with wave.open(src, "wb") as w:
        w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR)
        w.writeframes((np.clip(x, -1, 1) * 32767).astype("<i2").tobytes())
    sc.ex("file.import_audio", {"path": src.replace("\\", "/"), "new_tracks": True, "at": 0})
    sc.ex("track.new", {"format": "stereo", "kind": "audio", "name": "cap"})
    sc.ex("track.input", {"tracks": ["cap"], "input": inp})
    sc.ex("track.output", {"tracks": ["cap"], "output": "none"})
    sc.ex("mix.record_arm", {"tracks": ["cap"], "value": True})
    sess = os.path.join(out, "place.scraft").replace("\\", "/")
    sc.ex("session.save_as", {"path": sess})
    time.sleep(1.0)
    lat = sc.ex("ui.audio_device", {}).get("latency")
    print("reported latency:", json.dumps(lat))
    errors = []
    for k in range(takes):
        sc.ex("transport.rtz")
        sc.ex("transport.record")
        time.sleep(7.5)
        sc.ex("transport.stop")
        time.sleep(3.0)
        sc.ex("session.save", {})
        s = json.load(open(sess, encoding="utf-8"))
        sources = {v["id"]: v for v in s["sources"]}
        track = next(tr for tr in s["tracks"] if tr["name"] == "cap")
        clips = [c for c in track["playlists"][track.get("active_playlist", 0)]["clips"] if c["content"].get("Audio")]
        if not clips:
            print(f"take {k + 1}: no clip"); continue
        c = min(clips, key=lambda c: c["start"])
        a = c["content"]["Audio"]
        path = os.path.join(os.path.dirname(sess), sources[a["source"]]["path"])
        _, audio = read_wav(path)
        mag = np.abs(audio[:, 0])
        imp = int(np.argmax(mag > 0.15)) if mag.max() > 0.15 else -1
        if imp < 0:
            print(f"take {k + 1}: no impulse in {path}"); continue
        timeline = c["start"] + imp - a["offset"]
        # The 4 s sine must come back whole; less means the audio dropped out (the error is then unreliable).
        loud = np.flatnonzero(mag[imp + SR // 2:] > 0.1)
        span = int(loud[-1] - loud[0] + 1) if len(loud) else 0
        sine_ms = int(span / SR * 1000)
        # A whole 0.25-peak sine keeps about 71 % of its samples above 0.1 here; gaps lower that share.
        intact = sine_ms >= 3_990 and len(loud) >= 0.65 * span
        if intact:
            errors.append(timeline - SR)
        print(f"take {k + 1}: clip start {c['start']}, source offset {a['offset']}, impulse on the timeline {timeline}, "
              f"error {timeline - SR:+} samples, sine {sine_ms} ms of 4000{'' if intact else ' (DROPOUT: not counted)'}")
    if errors:
        print(f"errors: {errors}; spread {max(errors) - min(errors)}")


if __name__ == "__main__":
    main()
