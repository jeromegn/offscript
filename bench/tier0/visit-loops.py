"""Estimate call-free-loop exposure in a DWARF instruction profile of visit_tiers.

Usage: python3 bench/tier0/visit-loops.py SOURCE COMBINED_LOG PROFILE_DIRECTORY
Record one example process per directory, with perf.data and the tier0 catalog.
"""
import importlib.util
import json
from pathlib import Path
import re
import subprocess
import sys
from collections import Counter

source, log, directory = map(Path, sys.argv[1:])
profiler = Path(__file__).resolve().parents[2] / "scripts/tier0-profile.py"
spec = importlib.util.spec_from_file_location("tier0_profile", profiler)
profile = importlib.util.module_from_spec(spec)
spec.loader.exec_module(profile)

# The narrow column counts samples inside functions with a loop and no
# explicit call in that function. The broad column includes functions
# with calls elsewhere but a loop whose own syntax does not call.
parser = r"""
const fs = require("node:fs");
const source = fs.readFileSync(0, "utf8");
function dependency(name, bundled) {
  try { return require(name); }
  catch {
    const module = {exports: {}};
    new Function("exports", "module", process.binding("natives")[bundled])(module.exports, module);
    return module.exports;
  }
}
const acorn = dependency("acorn", "internal/deps/acorn/acorn/dist/acorn");
const walk = dependency("acorn-walk", "internal/deps/acorn/acorn-walk/dist/walk");
const functions = new Map();
const loops = new Map();
const isFunction = node => ["FunctionDeclaration", "FunctionExpression", "ArrowFunctionExpression"].includes(node.type);
const isLoop = node => ["ForStatement", "ForInStatement", "ForOfStatement", "WhileStatement", "DoWhileStatement"].includes(node.type);
const explicitCall = node => ["CallExpression", "NewExpression", "TaggedTemplateExpression", "AwaitExpression", "YieldExpression"].includes(node.type);
function loopInfo(node) {
  if (!loops.has(node)) loops.set(node, {call: false});
  return loops.get(node);
}
walk.fullAncestor(acorn.parse(source, {ecmaVersion: "latest"}), (node, _, ancestors) => {
  const owner = ancestors.findLast(isFunction);
  if (!owner) return;
  if (!functions.has(owner)) {
    functions.set(owner, {start: owner.start, end: owner.end, call: false, loops: []});
  }
  const row = functions.get(owner);
  if (isLoop(node)) row.loops.push(loopInfo(node));
  if (explicitCall(node)) {
    row.call = true;
    for (const loop of ancestors.slice(ancestors.lastIndexOf(owner) + 1).filter(isLoop)) {
      loopInfo(loop).call = true;
    }
  }
  if (isFunction(node)) {
    const parent = ancestors.at(-2);
    if (parent && (parent.method || parent.type === "MethodDefinition")) row.start = parent.start;
  }
});
console.log(JSON.stringify([...functions.values()].map(row => [
  row.start, row.end, row.loops.some(loop => !loop.call), row.loops.length > 0 && !row.call
])));
"""
src = source.read_text()
rows = json.loads(subprocess.check_output(["node", "-e", parser], input=src, text=True))
functions = {start: (end, loop, leaf) for start, end, loop, leaf in rows}
utf8 = src.encode()
units = src.encode("utf-16-le")
# Match the existing source-catalog identifier. This is solely attribution.
hash_value = 0xcbf29ce484222325
for at in range(0, len(units), 2):
    unit = int.from_bytes(units[at:at + 2], "little")
    hash_value = ((hash_value ^ unit) * 0x100000001b3) & ((1 << 64) - 1)
identity = (f"{hash_value:016x}", len(units) // 2)
catalog_file, = directory.glob("tier0-*.jsonl")
pid = int(catalog_file.stem.split("-")[1])
catalog = profile.load_catalog(catalog_file)
symbols = profile.Symbols(Path(f"/tmp/perf-{pid}.map"))
events = log.read_text().splitlines()
origin = float(next(l.split(",")[1] for l in events if l.startswith("origin,")))
page_tid = int(next(l.split(",")[1] for l in events if l.startswith("page_tid,")))
turns = []
installed = {}
spans = {}
worker = None
ticket = re.compile(r"TierUpTicket \{ store: (\d+), serial: (\d+) \}")
for line in events:
    if line.startswith("turn,"):
        _, visit, _, begin, end, *_ = line.split(",")
        turns.append((int(visit), float(begin), float(end)))
    elif line.startswith("worker,"):
        worker = ticket.search(line).groups()
    elif line.startswith("done,"):
        worker = None
    elif worker and line.startswith("ferroscript-tier0-tierup: "):
        spans.setdefault(worker, []).append(json.loads(line.split(": ", 1)[1])["sources"])
    elif line.startswith("install,") and line.endswith(",true"):
        batches = spans.get(ticket.search(line).groups(), [])
        if len(batches) != 1:
            continue
        when = origin + float(line.rsplit(",", 2)[1]) / 1000
        for script, start, end in batches[0]:
            if script or end > len(utf8):
                continue
            # Batch descriptors use UTF-8 bytes, the source catalog UTF-16 units.
            start = len(utf8[:start].decode().encode("utf-16-le")) // 2
            end = len(utf8[:end].decode().encode("utf-16-le")) // 2
            if start in functions and functions[start][0] == end:
                installed.setdefault(start, when)

def timestamped(stream, current):
    sample = re.compile(r"^(\d+) .*?PERF_RECORD_SAMPLE.*?: \d+/(\d+):")
    for line in stream:
        if match := sample.search(line):
            current[:] = int(match[1]) / 1e9, int(match[2])
        yield line

counts = [Counter(), Counter()]
hot = [Counter(), Counter()]
data = directory / "perf.data"
current = [0, 0]
with data.open("rb") as raw, subprocess.Popen(
    ["perf", "report", "-D", "-i", str(data)],
    stdout=subprocess.PIPE, text=True, errors="replace",
) as perf:
    for process, pc, _, sp, bp, stack in profile.samples(timestamped(perf.stdout, current), raw):
        at, tid = current
        if process != pid or tid != page_tid:
            continue
        visit = next((v for v, begin, end in turns if begin <= at <= end), None)
        if visit is None:
            continue
        c = counts[visit - 1]
        c["samples"] += 1
        token, kind = profile.interpreter_frame(symbols, pc, sp, bp, stack)
        if token or kind == "interpreter without source":
            c["interpreter"] += 1
        row = catalog.get(token)
        if row:
            name = row["name"] or "(anonymous)"
            key = (row["start"], name, (row["hash"], row["length"]) == identity)
            hot[visit - 1][key] += 1
        if not row or (row["hash"], row["length"]) != identity:
            continue
        start = row["start"]
        if start in functions:
            _, possible_loop, leaf = functions[start]
            c["mapped"] += 1
            c["possible_loop"] += possible_loop
            c["no_explicit_calls"] += leaf
            if visit == 1 and installed.get(start, float("inf")) <= at:
                c["active_after_install"] += 1
                c["active_after_install_possible_loop"] += possible_loop
    if perf.wait():
        raise SystemExit("perf report failed")
for i, c in enumerate(counts, 1):
    if not c["samples"]:
        raise SystemExit(f"missing page samples for visit {i}")
    top = [[*key, n] for key, n in hot[i - 1].most_common(5)]
    print(json.dumps(dict(visit=i, top_sources=top, **c)))
