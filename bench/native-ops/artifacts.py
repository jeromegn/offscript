#!/usr/bin/env python3
"""Canonical portable/native sizes, excluding content aliases and tier-0 shells."""
import argparse,json,re,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--labels',default='nativeops-base,nativeops-final');p.add_argument('--out',required=True);a=p.parse_args()
rows=[]
for label in a.labels.split(','):
 for cache in sorted((Path('target/generic-loop/cache')/label/'native').iterdir()):
  if not (cache.name.endswith('.n.js') or cache.name=='page.js'):continue
  root=cache/'runtimes';row=dict(label=label,file=cache.name)
  patterns={'runtime_wasm':r'runtime-v15-script-.*(?<!-tier0-entry)\.wasm','unit_wasm':r'unit-v15-.*-s[0-9a-f]{64}\.wasm','runtime_cwasm':r'runtime-v15-script-.*\.cwasm','unit_cwasm':r'unit-v15-.*-s[0-9a-f]{64}-[0-9a-f]+\.cwasm'}
  for key,pattern in patterns.items():
   matches=[f for f in root.iterdir() if re.fullmatch(pattern,f.name)]
   if len(matches)!=1:raise RuntimeError((label,cache.name,key,[f.name for f in matches]))
   artifact=matches[0];row[key]=artifact.stat().st_size
   if key.endswith('cwasm'):
    sections=subprocess.check_output(['size','-A',str(artifact)],text=True)
    match=re.search(r'^\.text\s+(\d+)',sections,re.M)
    if not match:raise RuntimeError(sections)
    row[key.replace('cwasm','text')]=int(match[1])
  rows.append(row)
Path(a.out).write_text(json.dumps(rows,indent=2)+'\n')
print(json.dumps(rows,indent=2))
