#!/usr/bin/env python3
"""Separate engine/Module reuse from per-store work. N=1 removes exit leaks.
Compare the N=8 minus N=1 increment with/without retaining Modules.
"""
import argparse,json,os,pathlib,random,resource,time
from measure import ROOT,PROGRAMS,spawn,perf
p=argparse.ArgumentParser();p.add_argument('--passes',default='perf');p.add_argument('--reps',type=int,default=15);p.add_argument('--cpu',type=int,default=4);p.add_argument('--programs',default='empty,page');p.add_argument('--modes',default='tiered,native');a=p.parse_args()
os.sched_setaffinity(0,{15});binary=ROOT/'target/startup-lazy/bin/experiment-final';out=ROOT/'target/startup-lazy/reuse';out.mkdir(parents=True,exist_ok=True)
x={'cpu':a.cpu,'load_start':os.getloadavg(),'rows':{}};jobs=[]
for name in a.programs.split(','):
 for mode in a.modes.split(','):
  key=name+'-'+mode
  for n in [1,8]:
   for cache in [0,1]:
    env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(ROOT/'target/startup-lazy/cache/final-control'/key),'STARTUP_REPEAT':str(n),'STARTUP_REUSE_ENGINE':'1'}
    if cache:env['STARTUP_REUSE_MODULES']='1'
    cmd=[str(binary),'run',*(['--tiered'] if mode=='tiered' else []),str(PROGRAMS[name])]
    jobkey=f'{key}/N{n}-cache{cache}';jobs.append((jobkey,cmd,env));x['rows'][jobkey]={'time':[],'perf':[],'rss':[]}
path=out/'receipt.json'
if path.exists():
 old=json.loads(path.read_text())
 for key,row in x['rows'].items():
  for kind in ['time','perf','rss']:
   if kind not in a.passes.split(','):row[kind]=old.get('rows',{}).get(key,{}).get(kind,[])
for kind in a.passes.split(','):
 for i in range(a.reps):
  order=jobs.copy();random.Random(121+i).shuffle(order)
  for key,cmd,env in order:
   r=perf(cmd,env,a.cpu,out/(key.replace('/','.')+'.perf.tmp')) if kind=='perf' else spawn(cmd,env,a.cpu,sample=(kind=='rss'))
   if kind!='perf' and r['exit']:raise RuntimeError((key,r))
   x['rows'][key][kind].append(r)
  x['load_end']=os.getloadavg();path.write_text(json.dumps(x,indent=2))
 print(kind,os.getloadavg(),flush=True)
