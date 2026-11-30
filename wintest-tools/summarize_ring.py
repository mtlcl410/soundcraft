"""Table from mon_ring.py runs: python summarize_ring.py <root> -> markdown on stdout.
One row per (scenario, launch buffer, case position): buffer running, reported in+out, trips (value x count),
added in buffers, ring frames/target/trimmed after the pass, verdict (every trip within one buffer of reported)."""
import collections, glob, json, os, sys
root = sys.argv[1]
print("| Scenario | Run | Case | Buffer | Rate | Reported in+out | Trips (value ×n) | Added (buffers) | Ring frames / target | Ring trimmed | Within 1 buffer |")
print("|---|---|---|---|---|---|---|---|---|---|---|")
allok, n = True, 0
for f in sorted(glob.glob(os.path.join(root, "*", "*", "result.txt"))):
    scen, run = f.split(os.sep)[-3], f.split(os.sep)[-2]
    summ = [l for l in open(f, errors="replace") if l.startswith("SUMMARY")]
    if not summ:
        print(f"| {scen} | {run} | (no summary) | | | | | | | | ✘ |"); allok = False; continue
    for r in json.loads(summ[-1][8:])["rows"]:
        buf = r.get("buf") or 0; rep = r["reported"]; trips = r["trips"]
        c = collections.Counter(trips)
        tv = ", ".join(f"{v}×{k}" for v, k in sorted(c.items())) or "none"
        add = sorted({round((t - rep) / buf, 2) for t in trips}) if buf else []
        ok = bool(trips) and len(trips) >= 5 and all(abs(t - rep) < buf for t in trips)
        allok &= ok; n += 1
        ring = (r.get("health") or {}).get("input") or {}
        print(f"| {scen} | {run} | {r['case']} | {buf} | {r.get('rate')} | {rep} | {tv} | {', '.join(f'{a:+g}' for a in add)} | "
              f"{ring.get('ring_frames')} / {ring.get('ring_target')} | {ring.get('ring_trimmed')} | {'✔' if ok else '✘'} |")
print(f"\n{n} passes; all within one buffer: {allok}")
