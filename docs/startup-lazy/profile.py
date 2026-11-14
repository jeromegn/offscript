#!/usr/bin/env python3
"""Low-rate fixed-period supplementary profiles, mapped native ELF symbols.
The optional perf map is explicitly tagged because it adds substantial work.
"""
import argparse,os,pathlib,subprocess
from measure import ROOT,PROGRAMS
p=argparse.ArgumentParser();p.add_argument('--map',action='store_true');p.add_argument('--reps',type=int,default=31);p.add_argument('--programs',default=','.join(PROGRAMS));p.add_argument('--modes',default='tiered,native');p.add_argument('--label',default='lowrate');a=p.parse_args()
binary=ROOT/'target/startup-lazy/bin/baseline';out=ROOT/'target/startup-lazy'/a.label;out.mkdir(parents=True,exist_ok=True)
for name in a.programs.split(','):
 for mode in a.modes.split(','):
  key=name+'-'+mode;cmd=[str(binary),'run',*(['--tiered'] if mode=='tiered' else []),str(PROGRAMS[name])]
  env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(ROOT/'target/startup-lazy/cache/baseline'/key)}
  if a.map:env['FERROSCRIPT_PERF_MAP']='1'
  for event,period in [('instructions:u','16000019'),('cycles:u','5000003')]:
   for i in range(a.reps):
    subprocess.run(['taskset','-c','2','perf','record','-q','-o',str(out/f'{key}.{event.split(":")[0]}.data.{i}'),'-e',event,'-c',period,'-d','--user-callchains','--call-graph','dwarf,8192','--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True)
  print(key,flush=True)
