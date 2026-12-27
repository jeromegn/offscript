#!/usr/bin/env python3
"""Compare paired production runs from run.py."""

import argparse
import json
from pathlib import Path

from run import APPS, ROUTES, summary


def schedule(run):
    return [
        (w["phase"], w["route"], w.get("target"), w["requests"] if w["phase"] == "paced" else None)
        for w in run["windows"]
    ]


def read_pairs(paths):
    pairs = {}
    for path in paths:
        for line in path.read_text().splitlines():
            run = json.loads(line)
            app, runtime = run["app"], run["runtime"]
            if any(w["phase"] == "profile" for w in run["windows"]):
                raise ValueError(f"cannot use a call profile as a timing run in {path}")
            if app not in APPS or runtime not in ("offscript", "node") or run["smoke"]:
                raise ValueError(f"expected a production run, got {app} {runtime} in {path}")
            pair = pairs.setdefault(app, {})
            if runtime in pair:
                raise ValueError(f"duplicate {app} {runtime} run")
            pair[runtime] = run
    if not pairs:
        raise ValueError("no runs found")
    for app, pair in pairs.items():
        if len(pair) != 2:
            raise ValueError(f"need both runtimes for {app}")
        os_run, node = pair["offscript"], pair["node"]
        for field in ("entry_sha256", "server_cpus", "client_cpus"):
            if os_run[field] != node[field]:
                raise ValueError(f"{app} runs differ in {field}")
        if schedule(os_run) != schedule(node):
            raise ValueError(f"{app} runs differ in measurement windows or load")
    return pairs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", type=Path, nargs="+")
    args = parser.parse_args()
    try:
        pairs = read_pairs(args.files)
    except (ValueError, KeyError, OSError) as exc:
        parser.error(str(exc))
    print("App   Route    Runtime        RPS   vs Node    p99 ms   vs Node   RSS MiB")
    for app, pair in pairs.items():
        stats = {key: summary(run) for key, run in pair.items()}
        for route in ROUTES:
            ref = stats["node"][route]
            for runtime in ("node", "offscript"):
                row = stats[runtime][route]
                rps, p99 = row["saturated_rps"], row["paced_p99_ms"]
                label = "HTML" if route == "/" else "JSON"
                print(f"{app:<6}{label:<9}{runtime:<11}{rps:7.0f}"
                      f"{rps / ref['saturated_rps']:10.1%}{p99:10.3f}"
                      f"{p99 / ref['paced_p99_ms']:10.1%}{row['paced_rss_mib']:10.1f}")


if __name__ == "__main__":
    main()
