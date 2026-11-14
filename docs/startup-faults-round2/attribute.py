#!/usr/bin/env python3
"""Untimed attribution: software fault addresses, kernel stacks, reads and smaps.
All heavy raw data stays in target. Sampling is not an exact fault census.
"""
import argparse,json,os,pathlib,random,subprocess,sys,time
sys.path.insert(0,str(pathlib.Path(__file__).resolve().parent));from measure import ROOT,P
p=argparse.ArgumentParser();p.add_argument('--reps',type=int,default=31);p.add_argument('--binary',default='target/startup-faults-round2/bin/baseline');p.add_argument('--cache-label',default='baseline');p.add_argument('--out-label');p.add_argument('--cpu-only',action='store_true');p.add_argument('--old',action='store_true');p.add_argument('--quiet',action='store_true');p.add_argument('--kind',choices=['faults','cycles','phases','detail','joint','full'],default='faults');a=p.parse_args()
os.sched_setaffinity(0,{15});base=ROOT/'target/startup-faults-round2';out=base/(a.out_label or a.kind);out.mkdir(exist_ok=True)
for case,source in P.items():
 env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(base/'cache'/a.cache_label/case)}
 if a.old:env.update({k:'0'for k in ['FERROSCRIPT_SKIP_FRESH_ZERO','FERROSCRIPT_MAP_LINK_HEADER','FERROSCRIPT_MAP_LINK_NAMES']})
 cmd=['taskset','-c','3',str(ROOT/a.binary),'run',*(['--tiered']if case.endswith('tiered')else[]),str(source)]
 if a.kind=='phases':
  for repeat in range(3):
   d=out/(case+'.'+str(repeat));d.mkdir(exist_ok=True)
   e={**env,'FERROSCRIPT_LOAD_TIMINGS':'1','FERROSCRIPT_LOAD_SMAPS_DIR':str(d),'FERROSCRIPT_RUN_FAST_EXIT':'0'}
   with (d/'stderr').open('w')as f:subprocess.run(['taskset','-c','3',*cmd],env=e,stderr=f,stdout=subprocess.DEVNULL,check=True)
  continue
 for n in range(a.reps):
  window=None
  if a.quiet:
   from quiet import wait_quiet
   window=wait_quiet()
  stem=out/(case+'.'+str(n));e=env.copy()
  if a.kind in ['faults','detail','joint','full']:
   if a.cpu_only:e['FERROSCRIPT_FAULT_RANGES']='1'
   else:e['FERROSCRIPT_LOAD_TIMINGS']='1'
  kernel_period=[2000033,2500009,3000017,3500039,4000037][n%5]
  event='page-faults'if a.kind=='faults'else'cycles:k';period='257'if a.kind=='faults'else str(kernel_period)
  record=['perf','record','-q','-m','128','-o',str(stem)+'.data','-e',event,'-c',period,'-d','--call-graph','dwarf,16384','--']
  if a.kind in ['detail','joint','full']:
   fault='page-faults/period=1,call-graph=dwarf,stack-size=1024/' if a.kind in ['detail','full'] else 'page-faults/period=1,call-graph=no/'
   record=['perf','record','-q','-m','128','-o',str(stem)+'.data','-e',fault,*(['-e',f'cycles/period={kernel_period},call-graph=fp/k']if a.kind in ['joint','full']else[]),'-d','--']
  # Raw read pointers plus FD paths can identify demand-zero destinations.
  trace=['strace','-f','-ttt','-T','-yy','-e','trace=openat,close,read,pread64,write','-e','raw=read,pread64','-o',str(stem)+'.strace']if a.kind in ['faults','detail','full']else[]
  with open(str(stem)+'.stderr','w')as f:subprocess.run([*record,*trace,*cmd],env=e,stdout=subprocess.DEVNULL,stderr=f,check=True)
  raw=subprocess.check_output(['perf','script','-D','-i',str(stem)+'.data'],stderr=subprocess.DEVNULL,text=True)
  (pathlib.Path(str(stem)+'.quality.json')).write_text(json.dumps({'throttled':'PERF_RECORD_THROTTLE'in raw,'lost':raw.count('PERF_RECORD_LOST'),'pre_window':window,'cycle_period':kernel_period}))
  with open(str(stem)+'.txt','w')as f:subprocess.run(['perf','script','-i',str(stem)+'.data','--show-mmap-events','--ns','-F','comm,pid,tid,time,event,ip,sym,dso,addr'],stdout=f,stderr=subprocess.DEVNULL,check=True)
 print(a.kind,case,flush=True)
