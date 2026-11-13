#!/usr/bin/env python3
"""Allocation/collection diagnostic runs, separate from instruction counts."""
import argparse,json,os,re,shutil,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',required=True);p.add_argument('--label',required=True);p.add_argument('--out',required=True);a=p.parse_args()
with open(a.out,'w') as out:
 for mode in ['native','interp']:
  for shape in ['long','short']:
   for suffix in ['0','n']:
    name=f'encode-ascii-{shape}.{suffix}.js';source=Path('target/generic-loop/cache')/a.label/mode/name;cache=Path('target/generic-loop/gc-cache')/a.label/mode/name
    if not cache.exists():shutil.copytree(source,cache)
    cache.chmod(0o700)
    env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(cache.resolve()),FERROSCRIPT_TIMINGS='1',FERROSCRIPT_LOAD_TIMINGS='1')
    args=[a.binary,'run']
    if mode=='interp':args+=['--tiered'];env['FERROSCRIPT_TIER_THRESHOLD']='inf'
    args+=['target/generic-loop/drivers/'+name]
    for rep in range(2):
     result=subprocess.run(['timeout','180','taskset','-c','22']+args,env=env,capture_output=True,text=True,check=True)
     if rep==0:continue
     lines=[line for line in result.stderr.splitlines() if line.startswith('[timings] gc ') or 'GC heap:' in line or 'linear memory' in line]
     row=dict(mode=mode,file=name,diagnostics=lines,load=Path('/proc/loadavg').read_text().strip())
     out.write(json.dumps(row)+'\n');print(json.dumps(row),flush=True)
