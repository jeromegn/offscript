#!/usr/bin/env python3
"""Attribute Linux x86-64 perf cpu-clock samples to tier-0 JavaScript."""

import argparse
from bisect import bisect_right
from collections import Counter
import json
from pathlib import Path
import re
import struct
import subprocess


SAMPLE = re.compile(
    r"0x([0-9a-f]+) \[0x([0-9a-f]+)\]: PERF_RECORD_SAMPLE.*?"
    r": (\d+)/\d+: (0x[0-9a-f]+) period: (\d+)"
)
REGISTER = re.compile(r"^\.{4} (BP|SP)\s+(0x[0-9a-f]+)")
STACK = re.compile(r"^\.\.\. ustack: size (\d+), offset (0x[0-9a-f]+)")
NATIVE_JS = re.compile(r"@\d+\.\d+(?:~.*)?$")
TOKEN_TAG = 0x46535430
TOKEN_OFFSET = 80  # Incoming argument, relative to this interpreter's RBP.


class Symbols:
    def __init__(self, path):
        # Each perf map is ordered by publication, so the last entry wins
        # for an address the JIT has reused.
        by_address = {}
        for row in path.read_text(encoding="utf-8").splitlines():
            base, size, name = row.split(maxsplit=2)
            base = int(base, 16)
            by_address[base] = (base + int(size, 16), name)
        self.starts = sorted(by_address)
        self.symbols = [by_address[base] for base in self.starts]

    def find(self, pc):
        index = bisect_right(self.starts, pc) - 1
        if index >= 0:
            end, name = self.symbols[index]
            if pc < end:
                return name
        return ""


def samples(report, data):
    sample = None
    registers = {}
    for row in report:
        if match := SAMPLE.search(row):
            sample = match.groups()
            registers.clear()
        elif sample and (match := REGISTER.match(row)):
            registers[match[1]] = int(match[2], 16)
        elif sample and (match := STACK.match(row)):
            offset, record_size, pid, pc, period = sample
            sample = None
            if "SP" not in registers or "BP" not in registers:
                continue
            stack_size, offset_in_record = int(match[1]), int(match[2], 16)
            # perf prints the offset of the stack size word within this
            # sample and the actual number of usable bytes of stack data.
            start = offset_in_record + 8
            if start + stack_size > int(record_size, 16):
                raise ValueError("perf reported a stack outside its sample record")
            data.seek(int(offset, 16) + start)
            stack = data.read(stack_size)
            yield int(pid), int(pc, 16), int(period), registers["SP"], registers["BP"], stack


def interpreter_frame(symbols, pc, sp, bp, stack):
    def word(address):
        return struct.unpack_from("<Q", stack, address - sp)[0]

    leaf = pc
    while pc > 0:
        name = symbols.find(pc)
        if name == "fs_tier0_loop" or name.endswith("::fs_tier0_loop"):
            if sp <= bp and bp + TOKEN_OFFSET + 8 <= sp + len(stack):
                token = word(bp + TOKEN_OFFSET)
                source_id = token & 0xffffffff
                if token >> 32 == TOKEN_TAG and source_id:
                    return source_id, "js" if pc == leaf else "helper"
            # A known inner interpreter with missing metadata stops the walk.
            return 0, "interpreter without source"
        if NATIVE_JS.search(name):
            return 0, "native JavaScript"
        if not (sp <= bp and bp + 16 <= sp + len(stack)) or bp % 8:
            break
        previous, address = word(bp), word(bp + 8)
        if previous <= bp:
            break
        bp, pc = previous, address - 1  # The return IP follows the call.
    return 0, "outside a captured interpreter frame"


def load_catalog(path):
    with path.open(encoding="utf-8") as source:
        rows = {}
        for line in source:
            if not line.endswith("\n"):
                break  # Interrupted during the last append.
            row = json.loads(line)
            rows[row["id"]] = row
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path, help="perf record --call-graph dwarf,16384 output")
    parser.add_argument("catalog", type=Path, help="tier0-PID.jsonl from the profiled process")
    parser.add_argument("--perf-map", type=Path, help="defaults to /tmp/perf-PID.map")
    args = parser.parse_args()
    match = re.fullmatch(r"tier0-(\d+)\.jsonl", args.catalog.name)
    if not match:
        parser.error("the catalog filename must be tier0-PID.jsonl")
    pid = int(match[1])
    events = subprocess.run(
        ["perf", "evlist", "-i", str(args.data)], check=True, capture_output=True, text=True,
    ).stdout.splitlines()
    if events != ["cpu-clock:u"]:
        parser.error("record exactly one event with perf record -e cpu-clock:u")
    catalog = load_catalog(args.catalog)
    symbols = Symbols(args.perf_map or Path(f"/tmp/perf-{pid}.map"))
    total = Counter()
    helpers = Counter()
    unattributed = Counter()
    command = ["perf", "report", "-D", "-i", str(args.data)]
    with args.data.open("rb") as data, subprocess.Popen(
        command, stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
    ) as report:
        for process, pc, period, sp, bp, stack in samples(report.stdout, data):
            if process != pid:
                continue
            id, kind = interpreter_frame(symbols, pc, sp, bp, stack)
            if id in catalog:
                total[id] += period
                if kind == "helper":
                    helpers[id] += period
            else:
                unattributed[kind if not id else "interpreter without source"] += period
        if report.wait():
            parser.error("perf report could not read the recording")
    if not total and not unattributed:
        parser.error(f"no samples with BP, SP and a user stack for PID {pid}")
    print(f"{'CPU ms':>12} {'Helper ms':>12}  JavaScript function")
    for id, ns in total.most_common():
        row = catalog[id]
        location = row["url"] or f'{row["hash"]}.{row["length"]}'
        position = f'{row["line"]}:{row["column"]}' if row["line"] else f'offset {row["start"]}'
        print(f'{ns / 1e6:12.3f} {helpers[id] / 1e6:12.3f}  '
              f'{row["name"] or "<anonymous>"} ({location}:{position})')
    for kind, ns in unattributed.most_common():
        print(f"{ns / 1e6:12.3f} {'':>12}  [{kind}]")


if __name__ == "__main__":
    main()
