#!/usr/bin/env python3
"""Measure before-main and after-main CPU with process rusage and wait4.
The final interval includes Rust/C exit and exit_mmap; it is not a kernel stack profile.
"""
import argparse,json,os,pathlib,random,statistics,time
from measure import ROOT,PROGRAMS,spawn
p=argparse.ArgumentParser();p.add_argument('--prepare',action='store_true');p.add_argument('--reps',type=int,default=31);a=p.parse_args();os.sched_setaffinity(0,{15})
binary=ROOT/'target/startup-lazy/bin/experiment-v6';out=ROOT/'target/startup-lazy/kernel-usage';out.mkdir(parents=True,exist_ok=True)
jobs=[];x={'load_start':os.getloadavg(),'cpu':3,'rows':{}}
for name,path in PROGRAMS.items():
 for mode in ['tiered','native']:
  key=name+'-'+mode;cache=ROOT/'target/startup-lazy/cache/kernel-v6'/key;cache.mkdir(parents=True,mode=0o700,exist_ok=True)
  env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache),'STARTUP_EXIT_USAGE':'1'}
  cmd=[str(binary),'run',*(['--tiered'] if mode=='tiered' else []),str(path)];jobs.append((key,cmd,env));x['rows'][key]=[]
  if a.prepare:
   r=spawn(cmd,env,14,log=out/(key+'.warm.log'));assert r['exit']==0;spawn(cmd,env,14)
if a.prepare:print('prepared',flush=True);raise SystemExit
for i in range(a.reps):
 order=jobs.copy();random.Random(77+i).shuffle(order)
 for key,cmd,env in order:
  path=out/(key+f'.{i}.log');r=spawn(cmd,env,3,log=path);assert r['exit']==0
  marks={}
  for line in path.read_text().splitlines():
   if line.startswith('susage,'):
    _,name,user,sys,fault=line.split(',');marks[name]={'user_ms':int(user)/1000,'sys_ms':int(sys)/1000,'minor':int(fault)}
  r['marks']=marks;x['rows'][key].append(r)
 x['load_end']=os.getloadavg();(out/'receipt.json').write_text(json.dumps(x,indent=2))
print('measured',os.getloadavg(),flush=True)
