#!/usr/bin/env python3
"""Measure a warm Preact render, excluding fixed setup and native compilation."""

import argparse
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile


# UTF-16 code units in the rendered catalog, checked against the reference.
PAGE_UNITS = {4: 1277, 12: 3472, 96: 26621}


def renderer(count, after_init=False, cards=12):
    # Keep the same unbundled page and package imports as the HTTP workload.
    app = Path(__file__).with_name("app.mjs").read_text()
    products = app[app.index("import { h }"):app.index("const OrderPayload")]
    # The compute filter keeps every other product.
    products = products.replace("length: 24", f"length: {2 * cards}", 1)
    components = app[app.index("function ProductCard"):app.index("const app =")]
    setup = products + components + """const category = 'compute';
const items = PRODUCTS.filter((p) => p.category === category);
let inStockCount = 0;
for (let i = 0; i < items.length; i++) if (items[i].stock > 0) inStockCount++;

"""
    loop = """const N = %d;
let total = 0;
for (let i = 0; i < N; i++) {
  total += renderToString(h(CatalogPage, { category, items, inStockCount })).length;
}
if (total !== N * %d) throw new Error('unexpected len: ' + total + ' vs ' + (N * %d));
console.log('ok', total);
""" % (count, PAGE_UNITS[cards], PAGE_UNITS[cards])
    # Module-level writes must finish before the runtime can cache settled
    # bindings. HTTP handlers run after that point, unlike a top-level loop.
    if after_init:
        loop = "Promise.resolve().then(() => {\n" + loop + "});\n"
    return setup + loop


def sample(binary, module, cache, cpu, count, warmup, cards=12):
    command = [binary, "run", "--link", "whole", module]
    env = dict(os.environ, LC_ALL="C", OFFSCRIPT_CACHE_DIR=str(cache), OFFSCRIPT_TIMINGS="1")
    if not warmup:
        command = ["taskset", "-c", str(cpu), "perf", "stat", "-x,", "-e",
                   "instructions:u,cycles:u", "--", *command]
    proc = subprocess.run(command, env=env, capture_output=True, text=True)
    if proc.returncode or proc.stdout.strip() != f"ok {PAGE_UNITS[cards] * count}":
        raise RuntimeError(f"{command}: {proc.stdout}\n{proc.stderr}")
    if warmup:
        return
    counts = {}
    for line in proc.stderr.splitlines():
        fields = line.split(",")
        if len(fields) > 2 and fields[2] in ("instructions:u", "cycles:u"):
            counts[fields[2]] = int(fields[0])
        if line.startswith("[timings] gc "):
            stats = dict(re.findall(r"(\w+)=(\d+)", line))
            counts["gc_bytes"] = int(stats["occupied_bytes"]) + int(stats["reclaimed_occupancy_bytes"])
        if line.startswith("[timings] run "):
            counts["run_us"] = float(line.split()[2]) * 1000
    if len(counts) != 4 or "[timings] Wasmtime compile " in proc.stderr:
        raise RuntimeError(f"Missing counters or native cache miss\n{proc.stderr}")
    return counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", nargs="+", type=Path, help="Offscript CLI(s) to compare")
    parser.add_argument("--cpu", type=int, default=4)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--cards", type=int, choices=sorted(PAGE_UNITS), default=12,
                        help="number of products in the filtered page")
    parser.add_argument("--after-init", action="store_true",
                        help="render after the module graph has evaluated, as HTTP handlers do")
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    small, large = (125, 500) if args.cards == 96 else (1000, 4000)
    with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parent) as tmp:
        root = Path(tmp)
        targets = []
        for index, binary in enumerate(args.binaries):
            modules = {}
            cache = root / f"cache-{index}"
            for count in (small, large):
                source = root / f"ssr_{count}.mjs"
                source.write_text(renderer(count, args.after_init, args.cards))
                module = root / f"{index}-{count}.wasm"
                subprocess.run([binary, "compile", "--link", "whole", "--wasm", source, "-o", module],
                               check=True, env=dict(os.environ, OFFSCRIPT_CACHE_DIR=str(cache)),
                               stdout=subprocess.DEVNULL)
                sample(binary, module, cache, args.cpu, count, True, args.cards)
                modules[count] = module
            targets.append((binary, cache, modules, []))

        for i in range(args.rounds):
            for binary, cache, modules, rows in targets[::1 if i % 2 == 0 else -1]:
                a, b = [sample(binary, modules[n], cache, args.cpu, n, False, args.cards) for n in (small, large)]
                rows.append({k: (b[k] - a[k]) / (large - small) for k in a})
        for binary, _, _, rows in targets:
            medians = {k: statistics.median(row[k] for row in rows) for k in rows[0]}
            print(json.dumps({"binary": str(binary), "per_render": medians, "samples": rows}))


if __name__ == "__main__":
    main()
