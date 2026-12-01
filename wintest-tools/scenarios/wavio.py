"""WAV read/write and pulse analysis without numpy (standard library only; TEST ONLY).

read_ch0(path) -> (rate, array('h'))   channel 0 at 16-bit resolution (24/32-bit and float are reduced to
                                         their top 16 bits, which is plenty for threshold detection)
write_pulses(path, rate, seconds, first, period, amp)   mono 16-bit file with one-sample pulses
analyse(...)                            pulses on a grid: placement error, missing pulses, monitor echoes"""
import array, struct, sys, wave

FULL = 32768.0


def write_pulses(path, rate, seconds, first, period, amp):
    n = int(seconds * rate)
    a = array.array("h", bytes(2 * n))
    v = int(round(amp * 32767))
    t, k = first, 0
    while True:
        i = int(round(t * rate))
        if i >= n:
            break
        a[i] = v
        k += 1
        t = first + k * period
    if sys.byteorder != "little":
        a.byteswap()
    with wave.open(path, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(rate)
        w.writeframes(a.tobytes())
    return k


def read_ch0(path):
    """(rate, array('h')) of channel 0, for PCM 16/24/32 and float 32 WAV/RF64."""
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
            data = memoryview(b)[body:body + size]
        i = body + size + (size & 1)
    tag, ch, rate, _, align, bits = fmt
    if tag == 0xFFFE:
        tag = 3 if bits == 32 and b"\x03\x00\x00\x00\x00\x00\x10\x00" in b[:200] else 1
    n = len(data) // align
    data = bytes(data[:n * align])
    if tag == 3:  # float 32: take channel 0 and scale
        f = array.array("f", data)
        if sys.byteorder != "little":
            f.byteswap()
        f = f[::ch]
        return rate, array.array("h", (max(-32768, min(32767, int(x * 32767))) for x in f))
    nbytes = bits // 8
    lo, hi = data[nbytes - 2::align], data[nbytes - 1::align]  # the top two bytes of channel 0
    buf = bytearray(2 * n)
    buf[0::2] = lo
    buf[1::2] = hi
    a = array.array("h", bytes(buf))
    if sys.byteorder != "little":
        a.byteswap()
    return rate, a


def first_above(a, start, stop, thr):
    """First index in [start, stop) with |a[i]| >= thr, or -1. Skips quiet blocks with C-speed max/min."""
    stop = min(stop, len(a))
    step = 512
    i = max(0, start)
    while i < stop:
        j = min(stop, i + step)
        blk = a[i:j]
        if blk and (max(blk) >= thr or min(blk) <= -thr):
            for k in range(i, j):
                if a[k] >= thr or a[k] <= -thr:
                    return k
        i = j
    return -1


def peak(a, start, stop):
    blk = a[max(0, start):min(stop, len(a))]
    return max((abs(x) for x in (max(blk), min(blk))), default=0) if blk else 0


def analyse(a, rate, clip_start, src_offset, clip_len, grid, mon_gain=0.1, echo_min=48):
    """Pulses of a take on a known timeline grid.

    a, rate: the take's channel 0; clip_start: the clip's timeline start (samples); src_offset: where the
    clip starts in the source file; clip_len: the clip's length; grid: the pulses' timeline positions
    (samples) that fall inside the clip. A pulse is the first sample at or above half the take's direct
    peak within +-20 ms of its grid point plus the take's own constant error (found from the loudest
    pulse); its placement error = timeline position - grid. Its monitor echo is the first sample at or
    above half of (that pulse's peak x mon_gain) from echo_min samples after the pulse to the next
    grid point; trip = echo - pulse, measured on the same edge.
    Returns dict: found, missing (grid indices), errors (samples), trips (samples), echo_ratio."""
    lo = src_offset
    hi = src_offset + clip_len
    to_idx = lambda tl: tl - clip_start + src_offset  # noqa: E731  timeline -> index in the source file
    inside = [g for g in grid if lo <= to_idx(g) < hi]
    if not inside:
        return {"found": 0, "expected": 0, "missing": [], "errors": [], "trips": [], "echo_ratio": []}
    win = int(0.02 * rate)
    # The direct pulses are the loudest thing in the take; their level sets the thresholds.
    top = 0
    for g in inside[: min(8, len(inside))]:
        top = max(top, peak(a, to_idx(g) - 4 * win, to_idx(g) + 4 * win))
    if top < 0.003 * FULL:  # nothing above -50 dBFS: no input
        return {"found": 0, "expected": len(inside), "missing": list(range(len(inside))), "errors": [], "trips": [],
                "echo_ratio": [], "peak_dbfs": None}
    thr = top * 0.5
    # A constant placement offset larger than the window (e.g. a missing latency compensation) is found
    # from the first pulse searched over a wide window.
    shift = 0
    k = first_above(a, to_idx(inside[0]) - int(0.2 * rate), to_idx(inside[0]) + int(0.2 * rate), thr)
    if k >= 0:
        shift = k - to_idx(inside[0])
    errors, trips, ratios, missing = [], [], [], []
    period = (inside[1] - inside[0]) if len(inside) > 1 else rate
    for n, g in enumerate(inside):
        c = to_idx(g) + shift
        k = first_above(a, c - win, c + win, thr)
        if k < 0:
            missing.append(n)
            continue
        errors.append(k - to_idx(g))
        p = peak(a, k, k + 64)
        ethr = max(p * mon_gain * 0.5, 0.0005 * FULL)
        e = first_above(a, k + echo_min, k + period - win, ethr)
        if e >= 0:
            trips.append(e - k)
            ratios.append(round(peak(a, e, e + 64) / max(p, 1), 3))
    import math
    return {"found": len(errors), "expected": len(inside), "missing": missing, "errors": errors, "trips": trips,
            "echo_ratio": ratios, "peak_dbfs": round(20 * math.log10(top / FULL), 1)}
