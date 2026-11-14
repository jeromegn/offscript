#!/usr/bin/env python3
"""Warm controlled runtime variants, then measure the same scripts in each.
No timed pass until warm-up is complete. A --time pass is separate.
"""
import argparse,pathlib,subprocess,os,json
from measure import ROOT
p=argparse.ArgumentParser();p.add_argument('--binary',default='target/startup-lazy/bin/experiment');p.add_argument('--time',action='store_true');p.add_argument('--reps',type=int,default=15);p.add_argument('--variants',default='all');a=p.parse_args()
variants={'type-base':{},'size-base':{},'web-none':{'STARTUP_WEB_GROUPS':'none'},'web-four':{'STARTUP_WEB_GROUPS':'four'},
 'fn256':{'STARTUP_PAD_FUNCTIONS':'256'},'fn1024':{'STARTUP_PAD_FUNCTIONS':'1024'},
 'global256':{'STARTUP_PAD_GLOBALS':'256'},'global1024':{'STARTUP_PAD_GLOBALS':'1024'},
 'type128':{'STARTUP_PAD_TYPES':'128'},'type512':{'STARTUP_PAD_TYPES':'512'},
 'text0':{'STARTUP_PAD_TEXT':'0'},'text1024':{'STARTUP_PAD_TEXT':'1024'},'text4096':{'STARTUP_PAD_TEXT':'4096'}}
if a.variants!='all':variants={k:variants[k] for k in a.variants.split(',')}
for label,env in variants.items():
 cmd=['python3','docs/startup-lazy/measure.py','--binary',a.binary,'--label',label,'--programs','empty,page','--modes','tiered,native','--cpu','2','--reps',str(a.reps),'--warmup','--passes','time,rss' if a.time else 'perf']
 for k,v in env.items():cmd+=['--env',k+'='+v]
 with (ROOT/'target/startup-lazy'/(label+('.time.log' if a.time else '.counts.log'))).open('w') as log:
  subprocess.run(cmd,cwd=ROOT,stdout=log,stderr=log,check=True)
 print(label,os.getloadavg(),flush=True)
