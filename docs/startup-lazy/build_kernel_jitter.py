#!/usr/bin/env python3
"""Supplement fixed-period kernel profiles with pre-exec phase jitter.
The wrapper makes a random number of stat calls before exec to vary initial PMU
phase. Its samples AND exec-transition stacks are excluded from attribution.
Target sources/cache/binary and the sampling period are unchanged. Not timing.
"""
import json,os,pathlib,random,subprocess
from measure import ROOT,PROGRAMS
out=ROOT/'target/startup-build/kernel-jitter';out.mkdir(exist_ok=True);os.sched_setaffinity(0,{15})
wrapper=out/'exec.py';wrapper.write_text('import os,sys\nfor _ in range(int(sys.argv[1])):os.stat("/proc/self/stat")\nos.execv(sys.argv[2],sys.argv[2:])\n')
x={'period':5000003,'reps':127,'load_start':os.getloadavg(),'kptr':pathlib.Path('/proc/sys/kernel/kptr_restrict').read_text()}
for name in ['empty','page']:
 env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(ROOT/f'target/startup-build/cache/kernel-{name}')}
 for i in range(127):
  cmd=['python3',str(wrapper),str(random.Random(991+i).randrange(10001)),str(ROOT/'target/startup-build/bin/baseline'),'run','--tiered',str(PROGRAMS[name])]
  with (out/f'{name}.{i}.stderr').open('w') as f:
   subprocess.run(['taskset','-c','3','perf','record','-q','-o',str(out/f'{name}.kernel.{i}.data'),'-e','cycles:k','-c','5000003','--call-graph','dwarf,8192','--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=f,check=True)
 print(name,flush=True)
x['load_end']=os.getloadavg();(out/'receipt.json').write_text(json.dumps(x,indent=2))
