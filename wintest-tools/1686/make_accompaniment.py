"""Fallback accompaniment for #1686 when the 11-21 S-MU2000 project is not on the PC.

Writes an eight-bar stereo WAV (4/4, 120 BPM, 48 kHz, 16-bit; 16 s of music + 2 s tail) laid out like
the 11-21 "Back to the Chorus" project: bars 1-4 a bass line on beats 1 and 3; bars 5-8 the bass on
1, 1.5, 3, 3.5 with kick, snare and hats; ONE crash at exactly 8.000 s (bar 5, SPP 64) and nothing else
in the first eighth of bar 5, so an exact start (SPP 64) hears one crash attack and a late start
(SPP 65, 8.125 s) does not. Hats are panned so the stereo gain fit has two different channels.
Also writes crash.wav (the crash alone, for the crash count). Deterministic (fixed seed); numpy only.

    python make_accompaniment.py <out dir>
"""
import sys
import wave
from pathlib import Path

import numpy as np

RATE = 48000
BEAT = 0.5  # 120 BPM


def write(path, x):
    with wave.open(str(path), "wb") as w:
        w.setparams((2, 2, RATE, 0, "NONE", ""))
        w.writeframes(np.round(np.clip(x, -32768, 32767)).astype("<i2").tobytes())


def main(out):
    g = np.random.default_rng(1686)
    n = int(18 * RATE)
    mix = np.zeros((n, 2))

    def add(at_beats, sig, pan=0.0):
        s = int(round(at_beats * BEAT * RATE))
        e = min(n, s + len(sig))
        l, r = np.cos((pan + 1) * np.pi / 4), np.sin((pan + 1) * np.pi / 4)
        mix[s:e, 0] += sig[: e - s] * l * np.sqrt(2)
        mix[s:e, 1] += sig[: e - s] * r * np.sqrt(2)

    def bass(freq, dur=0.35):
        k = np.arange(int(dur * RATE)) / RATE
        env = np.minimum(1, k / 0.004) * np.exp(-k / 0.18)
        return 5200 * env * (np.sin(2 * np.pi * freq * k) + 0.35 * np.sin(4 * np.pi * freq * k) + 0.15 * np.sin(6 * np.pi * freq * k))

    def kick():
        k = np.arange(int(0.3 * RATE))
        return 9000 * np.sin(2 * np.pi * np.cumsum(50 + 110 * np.exp(-k / 900)) / RATE) * np.exp(-k / 4500)

    def snare():
        k = np.arange(int(0.2 * RATE))
        return (g.normal(0, 4200, len(k)) + 2500 * np.sin(2 * np.pi * 190 * k / RATE)) * np.exp(-k / 2200)

    def hat():
        k = np.arange(int(0.06 * RATE))
        x = g.normal(0, 2600, len(k))
        x = np.diff(np.concatenate([[0], x]))  # brighter
        return x * np.exp(-k / 500)

    def crash():
        k = np.arange(int(1.6 * RATE))
        x = g.normal(0, 7000, len(k))
        x = 0.6 * x + 0.4 * np.diff(np.concatenate([[0], x]))
        return x * np.minimum(1, k / 24) * np.exp(-k / (0.45 * RATE))

    roots = [36, 33, 29, 31, 36, 29, 33, 31]  # as the 11-21 project (MIDI note numbers)
    for bar, root in enumerate(roots):
        f = 440 * 2 ** ((root - 69) / 12)
        for beat in ([0, 2] if bar < 4 else [0, 1.5, 2, 3.5]):
            off = 0.5 if (bar == 4 and beat == 0) else 0  # keep the first eighth of the chorus clear
            add(4 * bar + beat + off, bass(f if beat < 2 else f * 1.5))
        if bar >= 4:
            for beat in range(4):
                if bar == 4 and beat == 0:
                    continue
                add(4 * bar + beat, kick() if beat % 2 == 0 else snare())
            for beat in (0.5, 1.5, 2.5, 3.5):
                add(4 * bar + beat, hat(), pan=0.6)
    c = crash()
    add(16, c, pan=-0.3)
    peak = np.abs(mix).max()
    scale = min(1.0, 0.5 * 32767 / peak)  # about -6 dBFS peak
    mix *= scale
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    write(out / "accompaniment-8bars-120bpm-48k.wav", mix)
    solo = np.zeros((len(c), 2))
    l, r = np.cos((-0.3 + 1) * np.pi / 4) * np.sqrt(2), np.sin((-0.3 + 1) * np.pi / 4) * np.sqrt(2)
    solo[:, 0], solo[:, 1] = c * l * scale, c * r * scale
    write(out / "crash.wav", solo)
    first = int(16 * BEAT * RATE)
    clear = np.abs(mix[first: first + int(0.25 * RATE)] - solo[: int(0.25 * RATE)]).max()
    print(f"wrote {out / 'accompaniment-8bars-120bpm-48k.wav'} ({n / RATE:.1f} s, peak {np.abs(mix).max():.0f}) and crash.wav; "
          f"other material in the first eighth of bar 5: {clear:.1f} counts (expect ~0 plus the previous bar's decay)")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
