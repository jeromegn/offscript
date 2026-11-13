#!/usr/bin/env python3
"""Alternating warm page counts using the already isolated binary/mode caches."""
import argparse,json,os,re,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',action='append',required=True,help='cache-label=path');p.add_argument('--out',required=True);p.add_argument('--cpu',default='26');p.add_argument('--reps',type=int,default=5);a=p.parse_args()
with open(a.out,'a',buffering=1) as out:
 for mode in ['native','tiered']:
  for rep in range(-1,a.reps):
   for spec in (a.binary if rep%2 else a.binary[::-1]):
    label,binary=spec.split('=',1);cache=Path('target/generic-loop/cache')/label/mode/'page.js';cache.mkdir(parents=True,exist_ok=True);cache.chmod(0o700)
    env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(cache.resolve()));command=[str(Path(binary).resolve()),'run']
    if mode=='tiered':env['FERROSCRIPT_TIER_DETERMINISTIC']='1';command+=['--tiered']
    command+=['/data/ferro-agents/shared-bench/page.js']
    r=subprocess.run(['timeout','180','taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','--']+command,env=env,text=True,capture_output=True)
    count=re.search(r'^(\d+),,instructions:u',r.stderr,re.M)
    row=dict(label=label,mode=mode,file='/data/ferro-agents/shared-bench/page.js',rep=rep,returncode=r.returncode,instructions=int(count[1]) if count else None,stdout=r.stdout,load=Path('/proc/loadavg').read_text().strip())
    if rep>=0 or r.returncode:out.write(json.dumps(row)+'\n');print(json.dumps(row),flush=True)
    if r.returncode:raise RuntimeError(r.stderr)
