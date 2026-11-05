#!/usr/bin/env python3
"""Summarize actual GC stack maps on helper calls in a dumped interpreter CLIF.
Counts are explicit live-reference roots at each generated call site, including
inlined slow paths. Each GC slot has a store before and reload after the call;
ordinary register-allocation spills are additional.
"""
import argparse
from pathlib import Path
import json
import re
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('directory',type=Path)
p.add_argument('--output',type=Path)
a=p.parse_args()
files=list(a.directory.glob('*.clif'))
functions={}
for file in files:
    match=re.search(r'function u0:(\d+)\(',file.read_text())
    if match:
        name=file.name.split('--')[-1].removesuffix('.clif')
        functions[int(match[1])]=name
rows={}
for file in files:
    if '--t0_interp.' not in file.name and '--t0_op' not in file.name:continue
    text=file.read_text()
    callees={}
    for number,namespace,index in re.findall(r'fn(\d+) = colocated u(\d+):(\d+)',text):
        callees[number]=functions.get(int(index),f'builtin-{index}') if namespace=='0' else f'builtin-{index}'
    calls=[]
    for line in text.splitlines():
        match=re.search(r'\b(?:try_call|call|call_indirect)\s+(fn\d+|sig\d+)',line)
        if match:
            target=match[1]
            calls.append({'target':callees.get(target[2:],target) if target.startswith('fn') else target,
                'roots':len(re.findall(r'i32 @ ss\d+\+\d+',line)), 'stack_map':'stack_map=' in line})
    rows[file.name]={'explicit_gc_slots':len(re.findall(r'= explicit_slot 4,',text)),'calls':calls}
if a.output:a.output.write_text(json.dumps(rows,indent=2)+'\n')
print(json.dumps(rows,indent=2))
