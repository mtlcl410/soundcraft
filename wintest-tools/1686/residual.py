"""#1686 residual analysis: SoundCraft's ASIO 9/10 output against the Model 12 MAIN USB 11/12 return.

Rebuilt from the method in issue #1686 and the 11-21 tools (quality.py / measure.py, archived on the
fork branch wip/1669-stop-extra-f8 under handoff/experiments/g11-hardware/chorus-direct-asio-buffers):

1. Align the two stereo recordings ONCE per take (FFT cross-correlation of the mono sums). One lag for
   the whole take: re-aligning per block would hide dropped or repeated samples.
2. Fit a 2x2 stereo gain (least squares on frames where the output is above 50 counts).
3. Residual = observed return - predicted MAIN (output @ gain).
4. Peak step = the largest absolute change between consecutive residual samples on either channel,
   in 16-bit PCM counts. A take is flagged when it exceeds 16.
5. Low-level windows: 64-sample windows whose observed RMS is below 20 % of the predicted RMS while
   the predicted RMS exceeds 30 counts (RMS over both channels, as on 11-21).

Positive controls are run on copies of every real take (a 64-sample mute and a +256 one-sample
spike at the loudest part), as on 11-21. For each flagged step, --detail prints the best local lag
of 64-sample windows before and after it (the follow-up the issue asks for).

numpy only. Usage:
    python residual.py selftest
    python residual.py analyse <case dir> [...]  [--detail]   (pairs <take>-out.wav / <take>-in.wav)
"""
import json
import sys
import wave
from pathlib import Path

import numpy as np

RATE = 44100
STEP_FLAG = 16.0
WIN = 64


def stereo(path):
    with wave.open(str(path)) as w:
        assert w.getnchannels() == 2 and w.getsampwidth() == 2, path
        rate = w.getframerate()
        x = np.frombuffer(w.readframes(w.getnframes()), "<i2").astype(float).reshape(-1, 2)
    return x, rate


def align(x, y, max_lag):
    """Lag of y against x (y[n + lag] ~ x[n]) from the mono sums, one value for the whole take."""
    a, b = x.mean(1), y.mean(1)
    n = 1 << (len(a) + len(b) - 1).bit_length()
    corr = np.fft.irfft(np.fft.rfft(a[::-1], n) * np.fft.rfft(b, n), n)
    lag = int(np.argmax(corr)) - len(a) + 1
    if abs(lag) >= max_lag:
        raise ValueError(f"alignment lag {lag} frames is outside +/-{max_lag}")
    return lag


def mix2(x, m):
    """x (n, 2) times a 2x2 matrix without BLAS (numpy 2.0 + Accelerate warns spuriously on macOS)."""
    m = np.asarray(m, dtype=float)
    return x[:, :1] * m[0] + x[:, 1:] * m[1]


def paired(x, y, lag):
    ix, iy = max(0, -lag), max(0, lag)
    n = min(len(x) - ix, len(y) - iy)
    return x[ix:ix + n], y[iy:iy + n], ix, iy


def residual(x, y, rate=RATE):
    """The #1686 metrics for one take. x = output (ASIO 9/10), y = return (MAIN USB 11/12)."""
    lag = align(x, y, rate // 4)
    x, y, ix, iy = paired(x, y, lag)
    active = np.max(np.abs(x), axis=1) > 50
    if active.sum() < 2 * WIN:
        raise ValueError("output is silent: nothing to fit")
    gain = np.linalg.lstsq(x[active], y[active], rcond=None)[0]
    pred = mix2(x, gain)
    err = y - pred
    step = np.abs(np.diff(err, axis=0))  # (n-1, 2)
    per = step.max(axis=1)
    k = int(np.argmax(per))
    ch = int(np.argmax(step[k]))
    n = len(x) // WIN * WIN

    def rms(v):
        return np.sqrt((v[:n] ** 2).reshape(-1, WIN, 2).mean(axis=(1, 2)))

    sig, obs = rms(pred), rms(y)
    low = np.flatnonzero((sig > 30) & (obs < 0.2 * sig))
    flagged = np.flatnonzero(per > STEP_FLAG)
    return dict(
        lag_frames=lag,
        gain=gain.round(5).tolist(),
        frames_compared=int(len(x)),
        peak_step_counts=round(float(per[k]), 2),
        peak_step_channel="LR"[ch],
        peak_step_frame=k + 1,  # residual index (aligned) of the later sample of the step
        peak_step_time_s=round((k + 1 + iy) / rate, 4),  # on the return recording's clock
        steps_over_16=int(flagged.size),
        step_groups=len(np.split(flagged, np.flatnonzero(np.diff(flagged) > 256) + 1)) if flagged.size else 0,
        low_level_windows=int(low.size),
        low_level_times_s=((low * WIN + iy) / rate).round(4).tolist()[:12],
        clipped_return_frames=int((np.abs(y) >= 32767).any(axis=1).sum()),
        flagged=bool(per[k] > STEP_FLAG or low.size),
    )


def positive_controls(x, y, rate=RATE):
    """Copies of a real take with a 64-sample mute and a +256 spike must be flagged (same thresholds)."""
    r = residual(x, y, rate)
    lag = r["lag_frames"]
    xs, ys, ix, iy = paired(x, y, lag)
    pred = mix2(xs, r["gain"])
    peak = int(np.argmax(np.abs(pred).max(1)) // WIN * WIN)
    peak = min(peak, len(ys) - 2 * WIN)
    mute = y.copy()
    mute[iy + peak:iy + peak + WIN] = 0
    spike = y.copy()
    spike[iy + peak + WIN + 16, 0] += 256
    rm, rs = residual(x, mute, rate), residual(x, spike, rate)
    return dict(mute_low_windows=rm["low_level_windows"], mute_peak_step=rm["peak_step_counts"], spike_peak_step=rs["peak_step_counts"],
                ok=bool(rm["low_level_windows"] >= 1 and rs["peak_step_counts"] > STEP_FLAG))


def local_lags(x, y, r, rate=RATE, span=64, win=256, around=4096, centres=None):
    """Local lag (relative to the take's single lag) of 256-sample windows on both sides of each
    flagged step group, by normalised cross-correlation of the mono sums, so a wrong global gain
    cannot bias it. Windows whose output RMS is below 100 counts are skipped (no reliable lag)."""
    xs, ys, ix, iy = paired(x, y, r["lag_frames"])
    a, b = xs.mean(1), ys.mean(1)
    if centres is None:
        pred = mix2(xs, r["gain"])
        per = np.abs(np.diff(ys - pred, axis=0)).max(axis=1)
        q = np.flatnonzero(per > STEP_FLAG)
        centres = [(int(g[0]) + 1, int(g[-1]) + 1) for g in np.split(q, np.flatnonzero(np.diff(q) > 256) + 1)] if q.size else []
    out = []
    for first, last in centres[:20]:
        row = dict(start_s=round((first + iy) / rate, 4), samples=last - first + 1, windows=[])
        for k in range(max(span, first - around), min(len(b) - span - win, last + around), win):
            if k < first <= k + win:
                continue  # straddles the step
            ref = b[k:k + win]
            if np.sqrt((a[k:k + win] ** 2).mean()) < 100:
                continue
            best, lag = -2.0, 0
            for o in range(-span, span + 1):
                seg = a[k + o:k + o + win]
                c = float(seg @ ref / (np.linalg.norm(seg) * np.linalg.norm(ref) + 1e-9))
                if c > best:
                    best, lag = c, o
            row["windows"].append(dict(t_s=round((k + iy) / rate, 4), side="before" if k + win <= first else "after", local_lag=-lag, ncc=round(best, 4)))
        for side in ("before", "after"):
            lags = [w["local_lag"] for w in row["windows"] if w["side"] == side]
            row["median_lag_" + side] = float(np.median(lags)) if lags else None
        out.append(row)
    return out


def analyse(dirs, detail=False):
    rows = {}
    for d in map(Path, dirs):
        for f in sorted(d.glob("*-out.wav")):
            take = f.name[:-8]
            back = f.with_name(take + "-in.wav")
            if not back.exists():
                continue
            x, rx = stereo(f)
            y, ry = stereo(back)
            assert rx == ry, (f, rx, ry)
            r = residual(x, y, rx)
            r["controls"] = positive_controls(x, y, rx)
            meta = d / (take + ".json")
            if meta.exists():
                m = json.loads(meta.read_text())
                for k in ("in", "out"):
                    if k in m:
                        r[k + "_serial_gaps"] = m[k].get("serial_gaps")
                        r[k + "_sizes"] = m[k].get("sizes")
                        r[k + "_max_interval_ms"] = m[k].get("max_interval_ms")
                r["crashes"] = m.get("crashes")
                r["spp"] = m.get("spp")
            if detail and r["steps_over_16"]:
                r["local_lags"] = local_lags(x, y, r, rx)
            rows[f"{d.name}/{take}"] = r
            print(f"{d.name}/{take}: peak step {r['peak_step_counts']} ({r['peak_step_channel']}) at {r['peak_step_time_s']} s, "
                  f"steps>16 {r['steps_over_16']}, low-level {r['low_level_windows']}, lag {r['lag_frames']}, "
                  f"controls {'ok' if r['controls']['ok'] else 'FAIL'}{'  <-- FLAGGED' if r['flagged'] else ''}", flush=True)
    return rows


# ---------------------------------------------------------------- synthetic validation

def synth_take(seed=1, rate=RATE, seconds=10.0):
    """An output with drum-like transients and a bass line, and a 'return' that is the same signal
    delayed by 1326 frames, mixed by a 2x2 gain, with a little noise, both quantised to 16 bits."""
    g = np.random.default_rng(seed)
    n = int(seconds * rate)
    t = np.arange(n) / rate
    out = np.zeros((n, 2))
    beat = 0.5
    for i in range(int(seconds / beat)):
        s = int(i * beat * rate)
        k = np.arange(min(int(0.3 * rate), n - s))
        kick = 9000 * np.sin(2 * np.pi * (55 + 90 * np.exp(-k / 600)) * k / rate) * np.exp(-k / 3000)
        out[s:s + len(k)] += kick[:, None]
        if i % 2:
            sn = g.normal(0, 5000, len(k)) * np.exp(-k / 1500)
            out[s:s + len(k), 0] += 0.8 * sn
            out[s:s + len(k), 1] += sn
        h = s + int(beat * rate / 2)
        kh = np.arange(min(int(0.05 * rate), n - h))
        out[h:h + len(kh), 1] += g.normal(0, 2500, len(kh)) * np.exp(-kh / 300)
    out += 3000 * np.sin(2 * np.pi * 55 * t)[:, None] * np.array([1.0, 0.7])
    out = np.round(np.clip(out, -32768, 32767))
    lag = 1326
    mix = np.array([[0.62, 0.03], [0.02, 0.58]])
    ret = np.zeros((n + lag, 2))
    ret[lag:] = mix2(out, mix)
    ret += g.normal(0, 0.6, ret.shape)
    ret = np.round(np.clip(ret, -32768, 32767))
    return out, ret


def selftest():
    x, y = synth_take()
    clean = residual(x, y)
    print("clean copy:", {k: clean[k] for k in ("lag_frames", "gain", "peak_step_counts", "steps_over_16", "low_level_windows", "flagged")})
    assert clean["lag_frames"] == 1326 and not clean["flagged"] and clean["peak_step_counts"] < 8, clean

    glitch = y.copy()
    at = 1326 + 3 * RATE + 777
    glitch[at, 1] += 300  # one sample, right channel
    rg = residual(x, glitch)
    print("1-sample glitch:", {k: rg[k] for k in ("peak_step_counts", "peak_step_channel", "peak_step_time_s", "steps_over_16", "flagged")})
    assert rg["flagged"] and rg["peak_step_channel"] == "R" and abs(rg["peak_step_time_s"] - at / RATE) < 2 / RATE, rg

    small = y.copy()
    small[at, 0] += 6  # below the threshold: not flagged
    rs = residual(x, small)
    print("6-count blip:", rs["peak_step_counts"], rs["flagged"])
    assert not rs["flagged"]

    slip = np.delete(y, 1326 + 5 * RATE, axis=0)  # one sample dropped from the return
    rl = residual(x, slip)
    print("1-sample slip:", rl["peak_step_counts"], rl["steps_over_16"], rl["flagged"])
    assert rl["flagged"], rl

    mute = y.copy()
    loud = 1326 + int(np.argmax(np.abs(x).max(1))) // 64 * 64  # on the 64-sample window grid
    mute[loud:loud + 64] = 0
    rm = residual(x, mute)
    print("64-sample mute:", rm["low_level_windows"], rm["flagged"])
    assert rm["low_level_windows"] >= 1 and rm["flagged"], rm

    pc = positive_controls(x, y)
    print("positive controls on the clean copy:", pc)
    assert pc["ok"]

    cut = 5 * RATE  # where the sample went, on the output's clock
    det = local_lags(x, slip, rl, centres=[(cut - max(0, -rl["lag_frames"]), cut - max(0, -rl["lag_frames"]))])
    b4, af = det[0]["median_lag_before"], det[0]["median_lag_after"]
    print("median local lag around the slip, before/after:", b4, af)
    assert abs(b4 - af) == 1, det
    print("SELFTEST PASS")


if __name__ == "__main__":
    if len(sys.argv) < 2 or sys.argv[1] not in ("selftest", "analyse"):
        sys.exit(__doc__)
    if sys.argv[1] == "selftest":
        selftest()
    else:
        args = [a for a in sys.argv[2:] if not a.startswith("--")]
        rows = analyse(args, detail="--detail" in sys.argv)
        out = Path(args[0]).parent / "residual-summary.json" if len(args) > 1 else Path(args[0]) / "residual-summary.json"
        out.write_text(json.dumps(rows, indent=1))
        flagged = [k for k, r in rows.items() if r["flagged"]]
        print(f"{len(rows)} takes, {len(flagged)} flagged: {flagged}; controls failed: {[k for k, r in rows.items() if not r['controls']['ok']]}")
        print("wrote", out)
