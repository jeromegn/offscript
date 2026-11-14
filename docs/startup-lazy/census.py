#!/usr/bin/env python3
"""Diagnostic global read census; includes fs_global_get/typeof entry paths only.
It intentionally changes generated code; never use these runs as timings.
"""
import json,os,pathlib,subprocess
from measure import ROOT,PROGRAMS
out={}
for name,path in PROGRAMS.items():
 cache=ROOT/'target/startup-lazy/cache/census-v6'/(name+'-tiered');cache.mkdir(mode=0o700,parents=True,exist_ok=True)
 env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache),'STARTUP_CENSUS':'1'}
 cmd=['taskset','-c','14',str(ROOT/'target/startup-lazy/bin/census-v6'),'run','--tiered',str(path)]
 r=subprocess.run(cmd,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=240)
 (ROOT/'target/startup-lazy'/('census-'+name+'.log')).write_bytes(r.stdout+r.stderr)
 if r.returncode:raise RuntimeError((name,r.returncode,r.stderr.decode()[-3000:]))
 data={}
 for line in r.stderr.decode().splitlines():
  if line.startswith('census_reads,'):data['reads']=json.loads(line.split(',',1)[1])
  if line.startswith('census_initial_own,'):data['initial_own']=int(line.split(',')[1])
 out[name]=data;print(name,data,flush=True)
(ROOT/'docs/startup-lazy/census.json').write_text(json.dumps(out,indent=2))
