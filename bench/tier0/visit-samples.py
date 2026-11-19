"""Summarize perf script -F comm,tid,time,ip,sym --ns for a visit_tiers run."""
import re
import sys
from collections import Counter
from pathlib import Path

path = Path(sys.argv[1])
turns, images, first, finished = [], [], {}, {}
reused = Counter()
published = {}
has_replay = False
ticket = re.compile(r"TierUpTicket \{ store: (\d+), serial: (\d+) \}")
for row in path.read_text().splitlines():
    if row.startswith("turn,"):
        _, visit, n, begin, end, *_ = row.split(",")
        turns.append((float(begin), float(end), int(visit)))
    elif row.startswith("visit,"):
        current_visit = int(row.split(",")[1])
    elif row.startswith("done,"):
        finished[ticket.search(row).groups()] = float(row.rsplit(",", 2)[1])
    elif row.startswith("page_tid,"):
        page_tid = int(row.split(",")[1])
    elif row.startswith("origin,"):
        origin = float(row.split(",")[1])
    elif row.startswith("install,") and row.endswith(",true"):
        published[ticket.search(row).groups()] = float(row.rsplit(",", 2)[1])
    elif row.startswith("replay,") and row.endswith(",true"):
        has_replay = True
    elif row.startswith("image,"):
        tail = row.rsplit(",", 2)
        images.append((int(tail[1], 16), int(tail[2], 16), ticket.search(tail[0]).groups(), current_visit))

counts = [Counter(), Counter()]
visit = None
frames = []
native = re.compile(r"@\d+\.\d+(?:~.*)?$")

def charge():
    if visit is None:
        return
    kind = None
    seen = set()
    elapsed = (t - origin) * 1000
    for pc, name in frames:
        # A published batch can run under a scalar or other synthetic Wasm
        # name. Its machine-code address identifies the tier in that case.
        image = False
        for start, end, key, compiled_visit in reversed(images):
            if not (start <= pc < end and finished.get(key, float("inf")) <= elapsed):
                continue
            if compiled_visit == visit and published.get(key, float("inf")) <= elapsed:
                first.setdefault(key, elapsed)
                image = True
            elif compiled_visit < visit and has_replay:
                if key not in seen:
                    reused[key] += 1
                    seen.add(key)
                image = True
            break
        if kind is None:
            if name in ("fs_tier0_loop", "fs_tier0_run", "fs_tier0_recipe_loop"):
                kind = "tier0"
            elif image or native.search(name):
                kind = "native"
    counts[visit - 1][kind or "unattributed"] += 1

for line in sys.stdin:
    if not line.strip():
        charge()
        visit = None
        frames.clear()
    elif m := re.match(r"^visit-page\s+(\d+)\s+([\d.]+):", line):
        if int(m[1]) != page_tid:
            continue
        t = float(m[2])
        visit = next((v for begin, end, v in turns if begin <= t <= end), None)
    elif visit and (m := re.match(r"^\s+([\da-f]+)\s+(.*)$", line)):
        frames.append((int(m[1], 16), m[2].strip().split("::")[-1]))
charge()
for i, c in enumerate(counts, 1):
    print(i, c["tier0"], c["native"], c["unattributed"], sep=",")
with path.with_suffix(".first").open("w") as f:
    for (store, serial), when in first.items():
        print(store, serial, f"{when:.3f}", sep=",", file=f)
with path.with_suffix(".reused").open("w") as f:
    for (store, serial), samples in reused.items():
        print(store, serial, samples, sep=",", file=f)
