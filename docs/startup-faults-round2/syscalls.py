#!/usr/bin/env python3
"""Untimed syscall counts/timing and perf-trace fault evidence; raw logs in target."""
import os,pathlib,subprocess,re,json,statistics
from measure import ROOT,P
os.sched_setaffinity(0,{15});base=ROOT/'target/startup-faults-round2';out=base/'syscalls5';out.mkdir(exist_ok=True);rows={}
for case,source in P.items():
 for variant in ['old','all']:
  env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(base/'cache/final5'/case)}
  env.update({k:'0'if variant=='old'else'1'for k in ['FERROSCRIPT_SKIP_FRESH_ZERO','FERROSCRIPT_MAP_LINK_HEADER','FERROSCRIPT_MAP_LINK_NAMES']})
  cmd=[str(base/'bin/final5/baseline'),'run',*(['--tiered']if case.endswith('tiered')else[]),str(source)];stats=[]
  for n in range(7):
   path=out/(case+'.'+variant+'.'+str(n)+'.strace')
   subprocess.run(['strace','-c','-f','-o',str(path),'--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True,preexec_fn=lambda:os.sched_setaffinity(0,{3}))
   result={}
   for line in path.read_text().splitlines():
    m=re.match(r'\s*[\d.]+\s+([\d.]+)\s+\d+\s+(\d+)\s+(?:\d+\s+)?(\w+)$',line)
    if m:result[m[3]]={'syscall_seconds':float(m[1]),'calls':int(m[2])}
   stats.append(result)
  names=set().union(*stats);rows[case+'/'+variant]={name:{field:statistics.median(s.get(name,{}).get(field,0)for s in stats)for field in ['calls','syscall_seconds']}for name in sorted(names)}
  if variant=='old':
   with (out/(case+'.perf-trace-faults')).open('w')as f:
    probe=subprocess.run(['perf','trace','--no-syscalls','-F','all','-s','--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=f)
   rows[case+'/perf-trace']={'exit':probe.returncode}
  print(case,variant,flush=True)
(ROOT/'docs/startup-faults-round2/syscalls.json').write_text(json.dumps(rows,indent=2)+'\n')
