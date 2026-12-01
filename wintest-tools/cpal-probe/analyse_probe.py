#!/usr/bin/env python3
"""Analyse one cpal-probe take (stdlib only).

usage: python analyse_probe.py <log> [<wav>] [--thr X] [--period 48000]

From the log: frames per callback per stream (min/max/mode, the callbacks that differ from the
mode), callback gaps (a callback arriving more than 1.5 periods after the previous one), frames
per wall second, the first-callback offset between the streams, and the error callbacks.

From the WAV (the captured input channel): the pulses found, missing pulses, pulse-to-pulse
spacing and its slips against the period, the drift over the take, runs of exact zeros of 16
samples or more, and the raw round trip = first pulse's input index minus the output frame index
of that pulse (the output pulses sit at multiples of the period; the round trip is assumed to be
under one period).
"""

import struct
import sys
from collections import Counter


def parse_log(path):
    # [out]/[in]: idx,frames,cb_ns,ts_ns,wall_ns. asio-direct logs also have [asio]
    # (idx,buffer_index,callback_flag,sys_ns,dur_ns) and [pulses] (pulse,buffer_index,switch).
    meta, sections, cur = [], {"out": [], "in": [], "asio": [], "pulses": []}, None
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\n")
            if line.startswith("#"):
                meta.append(line[1:].strip())
            elif line.startswith("[") and line.endswith("]"):
                cur = line[1:-1] if line[1:-1] in sections else None
            elif cur and line and not line[0].isalpha():
                sections[cur].append(tuple(int(v) for v in line.split(",")))
    return meta, sections


def asio_report(rows, pulses):
    """asio-direct only: buffer index sequence, callback durations, pulses per buffer half."""
    if not rows:
        return
    idx = [r[1] for r in rows]
    repeats = sum(1 for a, b in zip(idx, idx[1:]) if a == b)
    dur = sorted(r[4] / 1e3 for r in rows)
    print(f"[asio] switches logged: {len(rows)}; index repeats (same half twice in a row): {repeats};"
          f" first indices {''.join(map(str, idx[:24]))}")
    print(f"  callback duration us: p50 {dur[int((len(dur) - 1) * 0.5)]:.1f}  p99 {dur[int((len(dur) - 1) * 0.99)]:.1f}"
          f"  max {dur[-1]:.1f}")
    if pulses:
        halves = "".join(str(p[1]) for p in pulses)
        print(f"  pulses written: {len(pulses)}; buffer half per pulse: {halves}")


def read_wav(path):
    with open(path, "rb") as f:
        data = f.read()
    if data[:4] != b"RIFF" or data[8:12] != b"WAVE":
        raise SystemExit(f"{path}: not a WAV")
    pos, fmt, rate, samples = 12, None, None, None
    while pos + 8 <= len(data):
        cid, size = data[pos:pos + 4], struct.unpack("<I", data[pos + 4:pos + 8])[0]
        body = data[pos + 8:pos + 8 + size]
        if cid == b"fmt ":
            fmt, ch, rate = struct.unpack("<HHI", body[:8])
            bits = struct.unpack("<H", body[14:16])[0]
            if fmt != 3 or ch != 1 or bits != 32:
                raise SystemExit(f"{path}: expected mono 32-bit float, got fmt={fmt} ch={ch} bits={bits}")
        elif cid == b"data":
            n = len(body) // 4
            samples = struct.unpack(f"<{n}f", body[:n * 4])
        pos += 8 + size + (size & 1)
    return rate, samples


def stream_report(name, rows, period):
    print(f"[{name}] callbacks logged: {len(rows)}")
    if not rows:
        return None
    frames = [r[1] for r in rows]
    c = Counter(frames)
    mode, mode_n = c.most_common(1)[0]
    print(f"  frames/callback: min {min(frames)}  max {max(frames)}  mode {mode} ({mode_n}/{len(frames)})")
    if len(c) > 1:
        print("  histogram: " + "  ".join(f"{k}:{v}" for k, v in sorted(c.items())))
        odd = [r for r in rows if r[1] != mode][:10]
        print("  first callbacks off the mode (idx, frames): " + ", ".join(f"({r[0]},{r[1]})" for r in odd))
    total = sum(frames)
    span = (rows[-1][4] - rows[0][4]) / 1e9
    if span > 0:
        fps = sum(frames[:-1]) / span
        print(f"  total frames {total}; frames per wall s {fps:.2f} (x{fps / period:.4f} of {period})")
    # Gaps: callback intervals (StreamInstant clock) much longer than the frames they carry.
    gaps = []
    for a, b in zip(rows, rows[1:]):
        dt = (b[2] - a[2]) / 1e9
        expect = a[1] / period
        if expect > 0 and dt > 1.5 * expect + 0.002:
            gaps.append((b[0], dt * 1e3, expect * 1e3))
    print(f"  callback gaps > 1.5 periods: {len(gaps)}" + (
        "  first: " + ", ".join(f"idx {i}: {d:.1f} ms (expect {e:.1f})" for i, d, e in gaps[:5]) if gaps else ""))
    # Timestamp sanity: playback/capture minus callback.
    lat = [(r[3] - r[2]) / 1e6 for r in rows]
    print(f"  ts - cb (ms): first {lat[0]:.3f}  min {min(lat):.3f}  max {max(lat):.3f}")
    return rows[0][4]


def find_pulses(x, thr, hold):
    pulses, i, n = [], 0, len(x)
    while i < n:
        if abs(x[i]) >= thr:
            j_end = min(n, i + hold)
            best = max(range(i, j_end), key=lambda k: abs(x[k]))
            pulses.append(best)
            i = j_end
        else:
            i += 1
    return pulses


def wav_report(samples, period, thr_arg):
    n = len(samples)
    peak = max((abs(v) for v in samples), default=0.0)
    print(f"[wav] {n} samples ({n / period:.2f} s), peak {peak:.4f}")
    if peak == 0.0:
        print("  ALL-ZERO input")
    thr = thr_arg if thr_arg is not None else max(0.01, 0.3 * peak)
    pulses = find_pulses(samples, thr, period // 4) if peak > 0 else []
    print(f"  threshold {thr:.4f}; pulses found: {len(pulses)}")
    if pulses:
        first = pulses[0]
        print(f"  raw round trip: first pulse at input {first} -> output pulse {first // period * period}"
              f" -> round trip {first % period} samples")
        mods = [p % period for p in pulses]
        print(f"  pulse index mod {period}: min {min(mods)}  max {max(mods)}  last {mods[-1]}")
    if len(pulses) > 1:
        sp = [b - a for a, b in zip(pulses, pulses[1:])]
        missing, slips = 0, []
        for s in sp:
            k = max(1, round(s / period))
            missing += k - 1
            slips.append(s - k * period)
        c = Counter(slips)
        print(f"  missing pulses (spacing ~k x period, k>1): {missing}")
        print(f"  spacing min {min(sp)}  max {max(sp)}")
        print("  slips vs period (slip:count): " + "  ".join(f"{k:+d}:{v}" for k, v in sorted(c.items())))
        bad = [(i, s, sl) for i, (s, sl) in enumerate(zip(sp, slips)) if sl != 0][:10]
        if bad:
            print("  first non-zero slips (pulse#, spacing, slip): " + ", ".join(f"({i},{s},{sl:+d})" for i, s, sl in bad))
        periods = round((pulses[-1] - pulses[0]) / period)
        drift = pulses[-1] - pulses[0] - periods * period
        secs = periods if periods else 1
        print(f"  drift first->last pulse: {drift:+d} samples over {periods} periods ({drift / secs:+.3f} samples/s)")
        # Least-squares slope of pulse index against its period number.
        ks = [round((p - pulses[0]) / period) for p in pulses]
        mk, mp = sum(ks) / len(ks), sum(pulses) / len(pulses)
        den = sum((k - mk) ** 2 for k in ks)
        if den:
            slope = sum((k - mk) * (p - mp) for k, p in zip(ks, pulses)) / den
            print(f"  fitted samples per period: {slope:.3f} ({slope - period:+.3f}/period)")
    # Exact-zero runs >= 16 samples.
    runs, i = [], 0
    while i < n:
        if samples[i] == 0.0:
            j = i
            while j < n and samples[j] == 0.0:
                j += 1
            if j - i >= 16:
                runs.append((i, j - i))
            i = j
        else:
            i += 1
    lead = runs[0][1] if runs and runs[0][0] == 0 else 0
    inner = [r for r in runs if r[0] != 0]
    print(f"  exact-zero runs >= 16: {len(inner)} after the start (leading zeros: {lead}),"
          f" {sum(r[1] for r in inner)} samples")
    if inner:
        print("  first runs (start, len): " + ", ".join(f"({a},{b})" for a, b in inner[:10]))
        print("  note: a digital loopback (e.g. BlackHole) is exact zero between pulses; judge runs on analog loops only")
    return pulses


def main():
    args = sys.argv[1:]
    thr, period = None, 48000
    if "--thr" in args:
        i = args.index("--thr")
        thr = float(args[i + 1])
        del args[i:i + 2]
    if "--period" in args:
        i = args.index("--period")
        period = int(args[i + 1])
        del args[i:i + 2]
    if not args:
        print(__doc__)
        raise SystemExit(2)
    meta, sec = parse_log(args[0])
    print(f"== {args[0]}")
    for m in meta:
        if not m.startswith(("out.frames_per_cb_hist", "in.frames_per_cb_hist")):
            print("  " + m)
    w_out = stream_report("out", sec["out"], period)
    w_in = stream_report("in", sec["in"], period)
    if w_out is not None and w_in is not None:
        d = (w_in - w_out) / 1e9
        print(f"first callback: in - out = {d * 1e3:+.3f} ms ({d * period:+.0f} frames)")
    asio_report(sec["asio"], sec["pulses"])
    if len(args) > 1:
        rate, samples = read_wav(args[1])
        if rate != period:
            print(f"  note: WAV rate {rate} != period {period}")
        pulses = wav_report(samples, period, thr)
        if sec["pulses"] and pulses:
            # Which written pulses arrived: pulse number k is expected near k * period + round trip.
            rt = pulses[0] % period
            got = {round((p - rt) / period) for p in pulses}
            marks = "".join("x" if p[0] in got else "." for p in sec["pulses"])
            miss = [(p[0], p[1]) for p in sec["pulses"] if p[0] not in got]
            print(f"  arrived per written pulse (x = found, . = missing): {marks}")
            if miss:
                c = Counter(h for _, h in miss)
                print(f"  missing pulses by buffer half: {dict(sorted(c.items()))}; first (pulse, half): {miss[:10]}")


if __name__ == "__main__":
    main()
