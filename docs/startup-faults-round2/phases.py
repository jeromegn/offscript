#!/usr/bin/env python3
"""Fault deltas at original release phase marks; diagnostic /proc work excluded."""
import json,re,statistics as S
from measure import ROOT,P
out={}
for case in P:
 rows=[]
 for d in (ROOT/'target/startup-faults-round2/phases').glob(case+'.*'):
  row={}
  for line in (d/'stderr').read_text().splitlines():
   m=re.match(r'ferroscript-load (.*?)\s+([\d.]+) ms total\s+([\d.]+) ms user\s+([\d.]+) ms sys\s+([\d.]+) ms minor faults (\d+)',line)
   if m:row[m[1]]=int(m[6])
  rows.append(row)
 out[case]={k:S.median(r.get(k,0)for r in rows)for k in ['guest entered','engine','program native','runtime native','instantiate','top level']}
(ROOT/'docs/startup-faults-round2/phase-faults.json').write_text(json.dumps(out,indent=2)+'\n');print(json.dumps(out,indent=2))
