#!/usr/bin/env python3
"""Turn a FERROSCRIPT_PROBE_FUNCTIONS run into a FERROSCRIPT_LAZY_EAGER list.

    FERROSCRIPT_PROBE_FUNCTIONS=probe.table ferroscript run script.js > probe.out
    scripts/lazy-eager-list.py probe.table probe.out > eager.txt
    FERROSCRIPT_LAZY_EAGER=eager.txt ferroscript run --lazy script.js

The table has one line per function (`id script line column end-line
end-column`); the run prints `probe <id>` the first time a function runs.
The list has the start (`line column`) of every function of script 0 that
ran, which lazy compilation then keeps eager (docs/lazy-compilation.md).
"""
import re
import sys

table = {}
for line in open(sys.argv[1]):
    fields = line.split()
    if len(fields) == 6:
        table[int(fields[0])] = (int(fields[1]), int(fields[2]), int(fields[3]))
ran = set()
for line in open(sys.argv[2], errors='replace'):
    match = re.match(r'probe (\d+)$', line.strip())
    if match:
        ran.add(int(match.group(1)))
for id in sorted(ran):
    script, line, column = table[id]
    if script == 0:
        print(line, column)
print(f'{len(table)} functions, {len(ran)} ran', file=sys.stderr)
