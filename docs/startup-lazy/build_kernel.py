#!/usr/bin/env python3
"""Kernel access probe + fixed-period own-process profile; no sysctl changes."""
import json,os,pathlib,subprocess
from measure import ROOT,PROGRAMS,spawn,perf
out=ROOT/'target/startup-build/kernel';out.mkdir(parents=True,exist_ok=True);os.sched_setaffinity(0,{15})
receipt={'paranoid':pathlib.Path('/proc/sys/kernel/perf_event_paranoid').read_text(),'kptr':pathlib.Path('/proc/sys/kernel/kptr_restrict').read_text(),'kallsyms_head':pathlib.Path('/proc/kallsyms').read_text()[:300],'load_start':os.getloadavg(),'rows':{}}
for name in ['empty','page']:
 cache=ROOT/f'target/startup-build/cache/kernel-{name}';cache.mkdir(mode=0o700,parents=True,exist_ok=True)
 env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache)};cmd=[str(ROOT/'target/startup-build/bin/baseline'),'run','--tiered',str(PROGRAMS[name])]
 for i in range(2):assert spawn(cmd,env,12,log=out/f'{name}.warm.{i}.log')['exit']==0
 receipt['rows'][name]={'perf':[]}
 for i in range(127):

  if i<31:receipt['rows'][name]['perf'].append(perf(cmd,env,3,out/f'{name}.stat.txt'))
  p=out/f'{name}.kernel.low.{i}.data';r=subprocess.run(['taskset','-c','3','perf','record','-q','-o',str(p),'-e','cycles:k','-c','5000003','--call-graph','dwarf,8192','--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,text=True)
  if r.returncode:receipt['error']=r.stderr;break
 for i in range(7):
  with (out/f'{name}.strace.{i}.txt').open('w') as f:subprocess.run(['taskset','-c','3','strace','-c','-f','--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=f,check=True)
 receipt['load_end']=os.getloadavg();(out/'receipt.json').write_text(json.dumps(receipt,indent=2));print(name,flush=True)
