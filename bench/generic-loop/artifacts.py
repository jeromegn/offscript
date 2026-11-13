#!/usr/bin/env python3
"""Count canonical portable and native artifacts, excluding cache aliases."""
import argparse,json
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--labels',default='base,checked');p.add_argument('--out',default='target/generic-loop/artifact-sizes.json');a=p.parse_args()
rows=[]
for label in a.labels.split(','):
 for cache in sorted((Path('target/generic-loop/cache')/label/'native').iterdir()):
  if not (cache.name.endswith('.n.js') or cache.name=='page.js'):continue
  runtime=cache/'runtimes'
  patterns={'runtime_wasm':'runtime-v15-script-7ff-*.wasm','unit_wasm':'unit-v15-*-s*.wasm','runtime_cwasm':'runtime-v15-script-7ff-*.cwasm','unit_cwasm':'unit-v15-*-s*.cwasm'}
  row=dict(label=label,file=cache.name)
  for key,pattern in patterns.items():
   matches=[f for f in runtime.glob(pattern) if not f.name.endswith('-tier0-entry.wasm')]
   if len(matches)!=1:raise RuntimeError((label,cache.name,key,len(matches)))
   row[key]=matches[0].stat().st_size
  rows.append(row)
Path(a.out).write_text(json.dumps(rows,indent=2)+'\n')
for row in rows:
 if row['label']!='checked':continue
 base=next(r for r in rows if r['label']=='base' and r['file']==row['file'])
 print(row['file'],*(f"{kind}: {100*((row['runtime_'+kind]+row['unit_'+kind])/(base['runtime_'+kind]+base['unit_'+kind])-1):+.4f}%" for kind in ['wasm','cwasm']))
