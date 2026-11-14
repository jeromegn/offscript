#!/usr/bin/env python3
"""Distinguish work actually deferred from work merely moved into execution."""
import json,os,statistics
from measure import ROOT,PROGRAMS,spawn
out=ROOT/'target/startup-lazy/reflection-phases';out.mkdir(exist_ok=True);result={}
for name in ['page','acorn']:
 for deferred in [False,True]:
  key=name+('/deferred' if deferred else '/control');rows=[]
  env={**os.environ,'STARTUP_PROBE':'1','FERROSCRIPT_CACHE_DIR':str(ROOT/'target/startup-lazy/cache/reflection-control'/(name+'-native'))}
  if deferred:env['STARTUP_DEFER_SOURCE_ID']='1'
  for i in range(9):
   log=out/f'{name}.{int(deferred)}.{i}.txt';r=spawn([str(ROOT/'target/startup-lazy/bin/experiment-reflection'),'run',str(PROGRAMS[name])],env,12,log=log);assert r['exit']==0
   d={}
   for line in log.read_text().splitlines():
    b=line.split(',')
    if b[0]=='sprobe':d[b[1]]=int(b[2])
   rows.append(d)
  result[key]={k:statistics.median(r[k] for r in rows) for k in ['source identity cache record program native','execution inclusive','runtime native','instantiate']}
(ROOT/'docs/startup-lazy/reflection-phases.json').write_text(json.dumps(result,indent=2));print(result)
