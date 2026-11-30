"""Table of monitor round trips per head and buffer from mac/<head>/<run>/result.txt."""
import glob, json, os, sys, collections
M = os.path.expanduser("~/sc-results4/overnight-1130/measure")
ca = json.load(open(f"{M}/ca-latency.json"))
fixed = sum(ca[d]["device_latency"] + ca[d]["safety_offset"] + max([s["latency"] for s in ca[d]["streams"]] or [0]) for d in ("input", "output"))
rows = collections.defaultdict(lambda: {"trips": [], "runs": 0, "reported": set(), "reapply": [], "missing": 0})
for f in sorted(glob.glob(f"{M}/mac/*/*/result.txt")):
    head, run = f.split("/")[-3:-1]; buf = int(run.split("-")[0][1:])
    s = [l for l in open(f) if l.startswith("SUMMARY ")]
    r = rows[(head, buf)]
    if not s: r["missing"] += 1; continue
    d = json.loads(s[-1][8:]); r["runs"] += 1; r["reported"].add(d["reported"])
    for row in d["rows"]:
        (r["reapply"] if "reapply" in run and row["case"] == "reapply" else r["trips"]).extend(row["trips"])
print(f"Core Audio fixed (ltnc+safety, in+out) = {fixed}; expected = {fixed} + 2*buffer\n")
print("| Buffer | Head | Launches | Trips (n) | Values (count) | Reported in+out | Core Audio in+out | Measured − expected | After 2 reopens |")
print("|---|---|---|---|---|---|---|---|---|")
for buf in (64, 128, 256, 1024):
    for head in ("main", "1736", "1737"):
        r = rows.get((head, buf))
        if not r: continue
        exp = fixed + 2 * buf
        c = collections.Counter(r["trips"]); cr = collections.Counter(r["reapply"])
        vals = ", ".join(f"{v}×{n}" for v, n in sorted(c.items()))
        diff = ", ".join(f"{v - exp:+d}" for v in sorted(c))
        rep = ",".join(str(x) for x in sorted(r["reported"]) if x) or "n/a"
        rv = ", ".join(f"{v}×{n} ({v-exp:+d})" for v, n in sorted(cr.items())) or "—"
        print(f"| {buf} | {head} | {r['runs']}{' (+%d missing)' % r['missing'] if r['missing'] else ''} | {len(r['trips'])} | {vals} | {rep} | {exp} | {diff} | {rv} |")
