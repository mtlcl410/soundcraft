"""CPU stress for scenario S7 (TEST ONLY, standard library only).

usage: python stress.py worker            one busy loop until killed (scen.py starts cpu_count - 1 of them)
       python stress.py run <n> <seconds> n busy worker processes for <seconds>, then stop them"""
import os, subprocess, sys, time


def worker():
    x = 0
    while True:
        x = (x * 1103515245 + 12345) & 0x7FFFFFFF


if __name__ == "__main__":
    if sys.argv[1:2] == ["worker"]:
        worker()
    elif sys.argv[1:2] == ["run"]:
        n, secs = int(sys.argv[2]), float(sys.argv[3])
        ps = [subprocess.Popen([sys.executable, os.path.abspath(__file__), "worker"]) for _ in range(n)]
        try:
            time.sleep(secs)
        finally:
            for p in ps:
                p.kill()
    else:
        raise SystemExit(__doc__)
