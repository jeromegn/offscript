#!/usr/bin/env python3
"""Uncalled nested functions: top-level only creates one outer function.
Generated inputs/artifacts remain under target; measure link vs restore slopes.
These functions are not globally hoisted, observable values until called.
"""
import json,os,pathlib,statistics,struct,subprocess
from measure import ROOT,spawn,perf
out=ROOT/'target/startup-lazy/script-slope';out.mkdir(exist_ok=True);os.sched_setaffinity(0,{15});result={}
for n in [0,1024,4096]:
 source=out/f'functions{n}.js';source.write_text('function outer(){\n'+''.join(f'function f{i:05}(){{return {i};}}\n' for i in range(n))+'return 1;}\n')
 cache=ROOT/f'target/startup-lazy/cache/script{n}';cache.mkdir(mode=0o700,exist_ok=True);env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache)}
 cmd=[str(ROOT/'target/startup-lazy/bin/experiment-final'),'run','--tiered',str(source)]
 r=spawn(cmd,env,12,log=out/f'{n}.warm.log');assert r['exit']==0;spawn(cmd,env,12)
 rows=[perf(cmd,env,12,out/f'{n}.perf.tmp') for _ in range(15)]
 phase=[]
 for i in range(9):
  log=out/f'{n}.phase-{i}.txt';r=spawn(cmd,{**env,'STARTUP_PROBE':'1'},12,log=log);assert r['exit']==0;d={}
  for line in log.read_text().splitlines():
   b=line.split(',')
   if b[0]=='sprobe':d[b[1]]={'instructions':int(b[2]),'minor':int(b[6])}
  phase.append(d)
 result[n]={'source_bytes':source.stat().st_size,'instructions':statistics.median(r['instructions:u'] for r in rows),'phases':{k:{f:statistics.median(r[k][f] for r in phase) for f in ['instructions','minor']} for k in phase[0]}}
 (out/'summary.json').write_text(json.dumps(result,indent=2));print(n,flush=True)
