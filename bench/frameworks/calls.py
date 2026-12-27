"""Estimate Wasm calls per request from a worker's hardware branch samples."""

from bisect import bisect_right
from collections import Counter
import json
from pathlib import Path
import subprocess


def summarize(lines, symbols, requests):
    # The last registration wins when learned code replaces a function.
    names = {}
    for line in symbols:
        address, size, name = line.rstrip().split(" ", 2)
        names[int(address, 16)] = (int(size, 16), name)
    starts = sorted(names)
    if not starts:
        raise RuntimeError("no Wasm symbols in the worker's perf map")

    targets = Counter()
    returns = samples = 0
    for line in lines:
        if not line.strip():
            continue
        period, *edges = line.split()
        returns += int(period)
        samples += 1
        for edge in edges:
            targets[int(edge.split("/", 2)[1], 16)] += 1
    if not targets or not returns or not requests:
        raise RuntimeError("no call samples, check perf event and branch recording support")

    # A stack has several recent calls per sample. Scale their distribution
    # by the estimated number of retired returns over the whole window.
    calls = Counter()
    for address, hits in targets.items():
        i = bisect_right(starts, address) - 1
        name = "[unmapped]"
        if i >= 0:
            size, symbol = names[starts[i]]
            if address < starts[i] + size:
                name = symbol
        calls[name] += hits
    scale = returns / (requests * targets.total())
    return dict(samples=samples, edges=targets.total(), returns_per_request=returns / requests,
                calls_per_request={name: round(n * scale, 3) for name, n in calls.most_common()})


def record(pid, event, directory, probe, timeout):
    tasks = Path(f"/proc/{pid}/task")
    workers = []
    for task in tasks.iterdir():
        try:
            if (task / "comm").read_text().startswith("offscript-http-"):
                workers.append(task)
        except FileNotFoundError:
            continue  # A background compiler thread exited during enumeration.
    if len(workers) != 1:
        raise RuntimeError(f"expected one HTTP worker, found {len(workers)}")
    data = Path(directory) / "calls.data"
    command = ["perf", "record", "-q", "-t", workers[0].name, "-e", event,
               "-c", "20011", "-j", "any_call,u", "-o", data, "--", *probe]
    sample = json.loads(subprocess.check_output(command, text=True, timeout=timeout))
    with Path(f"/tmp/perf-{pid}.map").open(errors="replace") as symbols, subprocess.Popen(
        ["perf", "script", "-i", data, "-F", "period,brstack"], text=True, stdout=subprocess.PIPE
    ) as perf:
        counts = summarize(perf.stdout, symbols, sample["requests"])
        if perf.wait():
            raise RuntimeError("failed to decode perf branch samples")
    data.unlink()
    return dict(event=event, requests=sample["requests"], **counts)
