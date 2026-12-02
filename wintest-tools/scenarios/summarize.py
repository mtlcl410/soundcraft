"""Tables from scen.py runs (TEST ONLY): python summarize.py <results root> [head ...] > summary.md

Layout: <root>/<head>/<run>/result.json (run = S0-r1, S1-b64-r2, S2, ...). One table per head with a data
column and an "intuitive use" column, then the per-head verdict: would a user need to intervene, and where."""
import collections, glob, json, os, sys

root = sys.argv[1]
heads = sys.argv[2:] or sorted(d for d in os.listdir(root) if os.path.isdir(os.path.join(root, d)))
SCEN = {"S0": "First run: one Apply, arm, Record", "S1": "Launch at a saved buffer", "S2": "Apply x3, same settings",
        "S3": "Rate 48 > 44.1 (> 44.1 again) > 48 kHz", "S3x": "Launch at a saved rate", "S4": "Buffer 256 > 64 > 1024 > 256", "S5": "Reconnect clicked x2 (user action)",
        "S6": "20 min monitoring + 10 min take", "S7": "CPU stress, 2 min take"}


def mark(ok):
    return "PASS" if ok is True else "FAIL" if ok is False else "n/a"


def short(res):
    ev = [f"{e['event']}: live {e['live_after_s']} s" + (f", resets {[r['ms'] for r in e['resets']]} ms" if e["resets"] else "") +
          (f", auto-reopen {e['auto_reopen']}" if e["auto_reopen"] else "") + (f", LEFT TO USER {e['left_to_user']}" if e["left_to_user"] else "")
          for e in res["events"]]
    tk = []
    for t in res["takes"]:
        s = f"{t['take']}: {t.get('found', 0)}/{t.get('expected', 0)} pulses"
        if t.get("placement"):
            s += f", place {t['placement']['median']} (spread {t['placement']['spread']})"
        if t.get("trips"):
            tr = sorted(set(t["trips"]))
            s += f", trip {tr[0]}" + (f"..{tr[-1]}" if len(tr) > 1 else "") + f" vs reported {t.get('reported_rt')} (buf {t.get('buffer_running')})"
        if t.get("xruns"):
            s += f", xruns {t['xruns']}"
        tk.append(s)
    return "<br>".join(ev + tk)


for head in heads:
    files = sorted(glob.glob(os.path.join(root, head, "*", "result.json")) + glob.glob(os.path.join(root, head, "*", "*", "result.json")))
    if not files:
        continue
    print(f"\n## {head}\n")
    print("| Run | Scenario | Data | Intuitive use | Numbers | Failed checks |")
    print("|---|---|---|---|---|---|")
    where = collections.OrderedDict()
    per_buf = collections.defaultdict(list)
    for f in files:
        res = json.load(open(f, encoding="utf-8"))
        run = os.path.relpath(os.path.dirname(f), os.path.join(root, head))
        v = res.get("verdict") or {}
        fails = [f"{c['kind'][0].upper()} {c['id']}" for c in res["checks"] if c["ok"] is False]
        print(f"| {run} | {res['scenario']} {SCEN.get(res['scenario'], '')} | {v.get('data')} | {v.get('intuitive')} | {short(res)} | {', '.join(fails) or '-'} |")
        for w in v.get("intervene_where", []):
            where.setdefault(res["scenario"], []).append(f"{run}: {w}")
        if res["scenario"] == "S1":
            for t in res["takes"]:
                if t.get("placement"):
                    per_buf[(res.get("saved_config") or {}).get("buffer_size")].append(t["placement"]["median"])
    if per_buf:
        print("\nS1 placement across launches (median error per launch, samples): " +
              "; ".join(f"{b}: {v} (spread {max(v) - min(v)})" for b, v in sorted(per_buf.items(), key=lambda x: x[0] or 0)))
    print(f"\n**{head}: a user would need to intervene: {'YES' if where else 'no'}**")
    for s, ws in where.items():
        for w in ws[:6]:
            print(f"- {s} {w}")
