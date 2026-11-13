#!/usr/bin/env python3
"""Separate warm native GC/storage diagnostics; no compilation in measurement."""
import argparse,json,os,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',action='append',required=True,help='cache-label=path');p.add_argument('--out',required=True);a=p.parse_args()
with open(a.out,'w',buffering=1) as out:
 for spec in a.binary:
  label,binary=spec.split('=',1)
  for shape in ['long','short']:
   for suffix in ['0','n']:
    name=f'encode-ascii-{shape}.{suffix}.js';cache=Path('target/generic-loop/cache')/label/'native'/name
    if not cache.exists():raise RuntimeError('populate private cache first')
    env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(cache.resolve()),FERROSCRIPT_TIMINGS='1',FERROSCRIPT_LOAD_TIMINGS='1')
    for rep in range(2):
     r=subprocess.run(['timeout','180','taskset','-c','22',str(Path(binary).resolve()),'run','target/generic-loop/drivers/'+name],env=env,capture_output=True,text=True,check=True)
     if rep==0:continue
     lines=[line for line in r.stderr.splitlines() if line.startswith('[timings] gc ') or 'GC heap:' in line or 'linear memory' in line]
     row=dict(label=label,mode='native',file=name,diagnostics=lines,load=Path('/proc/loadavg').read_text().strip());out.write(json.dumps(row)+'\n');print(json.dumps(row),flush=True)
