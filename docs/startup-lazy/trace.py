#!/usr/bin/env python3
"""Syscall counts/times, perf fixed-period profiles, per-phase CPU and smaps."""
import argparse,json,os,pathlib,subprocess
from measure import ROOT,PROGRAMS
p=argparse.ArgumentParser();p.add_argument('--binary',default='target/startup-lazy/bin/baseline');p.add_argument('--label',default='baseline');p.add_argument('--kind',choices=['strace','profile','phase'],required=True);p.add_argument('--programs',default=','.join(PROGRAMS));p.add_argument('--modes',default='tiered,native');p.add_argument('--reps',type=int,default=7);a=p.parse_args()
binary=str((ROOT/a.binary).resolve());out=ROOT/'target/startup-lazy'/a.label;out.mkdir(exist_ok=True,parents=True)
for name in a.programs.split(','):
 for mode in a.modes.split(','):
  key=name+'-'+mode;cmd=[binary,'run',*(['--tiered'] if mode=='tiered' else []),str(PROGRAMS[name])]
  env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(ROOT/'target/startup-lazy/cache'/a.label/key)}
  if a.kind=='strace':
   for i in range(a.reps):
    subprocess.run(['taskset','-c','14','strace','-qq','-c','-f','-o',str(out/f'{key}.strace-{i}.txt'),*cmd],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True)
   subprocess.run(['taskset','-c','14','strace','-qq','-ff','-ttt','-T','-yy','-o',str(out/f'{key}.trace'),*cmd],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True)
  elif a.kind=='phase':
   for i in range(a.reps):
    with (out/f'{key}.phase-{i}.txt').open('w') as log:
     subprocess.run(['taskset','-c','14',*cmd],env={**env,'FERROSCRIPT_LOAD_CPU':'1','STARTUP_PROBE':'1'},stdout=subprocess.DEVNULL,stderr=log,check=True)
   with (out/f'{key}.smaps.log').open('w') as log:
    subprocess.run(['taskset','-c','14',*cmd],env={**env,'FERROSCRIPT_LOAD_TIMINGS':'1','FERROSCRIPT_LOAD_SMAPS_DIR':str(out/(key+'.smaps'))},stdout=subprocess.DEVNULL,stderr=log,check=True)
  else:
   env['FERROSCRIPT_PERF_MAP']='1'
   for event,period in [('instructions:u','4000003'),('cycles:u','1000003'),('page-faults:u','1')]:
    dest=out/(key+'.'+event.split(':')[0]+'.data')
    for i in range(a.reps):
     subprocess.run(['taskset','-c','14','perf','record','-q','-o',str(dest)+f'.{i}','-e',event,'-c',period,'-d','--user-callchains','--call-graph','dwarf,8192','--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True)
  print(a.kind,key,flush=True)
