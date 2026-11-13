#!/usr/bin/env python3
"""Warm perf instruction counts, with a separate bounded cache per configuration/file."""
import argparse,json,os,re,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--cpu',default='24');p.add_argument('--binary',required=True);p.add_argument('--label',required=True);p.add_argument('--out',required=True);p.add_argument('--modes',default='native,tiered,interp');p.add_argument('--reps',type=int,default=1);p.add_argument('--timeout',default='180');p.add_argument('files',nargs='+');a=p.parse_args()
root=Path('target/generic-loop/cache')/a.label;root.mkdir(parents=True,exist_ok=True)
with open(a.out,'a',buffering=1) as out:
 for mode in a.modes.split(','):
  for f in a.files:
   cache=root/mode/Path(f).name;cache.mkdir(parents=True,exist_ok=True);cache.chmod(0o700)
   env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(cache.resolve()));args=[str(Path(a.binary).resolve()),'run']
   if mode!='native':args+=['--tiered']
   if mode=='tiered':env['FERROSCRIPT_TIER_DETERMINISTIC']='1'
   if mode=='interp':env['FERROSCRIPT_TIER_THRESHOLD']='inf'
   args+=[str(Path(f).resolve())]
   # Always discard a warm-up, even if the cache was already populated.
   for rep in range(-1,a.reps):
    cmd=['timeout',a.timeout,'taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','--']+args
    r=subprocess.run(cmd,env=env,capture_output=True,text=True,errors='replace')
    count=re.search(r'^(\d+),,instructions:u',r.stderr,re.M)
    row=dict(label=a.label,mode=mode,file=f,rep=rep,instructions=int(count[1]) if count else None,returncode=r.returncode,stdout=r.stdout[-2000:],stderr=r.stderr[-2000:] if r.returncode else '',load=Path('/proc/loadavg').read_text().strip())
    if rep>=0 or r.returncode:out.write(json.dumps(row)+'\n');print(json.dumps(row),flush=True)
    if r.returncode:break
