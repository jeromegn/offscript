#!/usr/bin/env python3
"""Median counts/elapsed syscall times from seven strace -c -f visits."""
import json,pathlib,statistics
from measure import ROOT
out={}
for name in ['empty','page']:
 rows=[]
 for p in (ROOT/'target/startup-build/kernel').glob(name+'.strace.*.txt'):
  r={}
  for line in p.read_text().splitlines():
   b=line.split()
   if len(b)>=5 and b[0][0].isdigit() and b[-1]!='total':
    try:r[b[-1]]={'calls':int(b[3]),'elapsed_ms':float(b[1])*1000}
    except ValueError:pass
  rows.append(r)
 out[name]={'runs':len(rows),'syscalls':{k:{f:statistics.median(r.get(k,{}).get(f,0) for r in rows)for f in ['calls','elapsed_ms']}for k in sorted(set().union(*rows))}}
(ROOT/'docs/startup-lazy/built-syscalls.json').write_text(json.dumps(out,indent=2)+'\n')
