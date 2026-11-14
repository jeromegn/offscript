#!/usr/bin/env python3
"""Additional release controls: private vs exported fields, early installer elision.
Only the empty tiered case; main slope.py covers empty/page in both modes.
"""
import argparse,os,pathlib,subprocess
from measure import ROOT
p=argparse.ArgumentParser();p.add_argument('--passes',default='perf,time,rss');p.add_argument('--reps',type=int,default=31);a=p.parse_args()
variants={'v7-base':{},'private-fn256':{'STARTUP_PAD_FUNCTIONS':'256','STARTUP_PAD_PRIVATE':'1'},'private-fn1024':{'STARTUP_PAD_FUNCTIONS':'1024','STARTUP_PAD_PRIVATE':'1'},'private-global256':{'STARTUP_PAD_GLOBALS':'256','STARTUP_PAD_PRIVATE':'1'},'private-global1024':{'STARTUP_PAD_GLOBALS':'1024','STARTUP_PAD_PRIVATE':'1'},'skip-web-early':{'STARTUP_SKIP_INSTALL':'fs_web_exc_install,fs_web_evt_install,fs_web_abort_install,fs_web_b64_install,fs_web_clone_install'}}
for label,env in variants.items():
 cmd=['python3','docs/startup-lazy/measure.py','--binary','target/startup-lazy/bin/experiment-v7','--label',label,'--programs','empty','--modes','tiered','--cpu','14','--reps',str(a.reps),'--warmup','--passes',a.passes]
 for key,value in env.items():cmd+=['--env',key+'='+value]
 with (ROOT/'target/startup-lazy'/(label+'.grid.log')).open('w') as log:subprocess.run(cmd,stdout=log,stderr=log,check=True)
 print(label,flush=True)
