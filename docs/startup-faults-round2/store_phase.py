#!/usr/bin/env python3
"""Direct second-Store phase timing, avoiding subtraction of process starts."""
import os,json,pathlib,re,random,statistics as S
from measure import ROOT,P,spawn
from quiet import wait_quiet,snapshot,busy
os.sched_setaffinity(0,{15});base=ROOT/'target/startup-faults-round2';out=base/'store-phase';out.mkdir(exist_ok=True);rows={c+'/'+v:[]for c in P for v in ['old','all']};windows=[];rep=0
while rep<31:
 pre=wait_quiet();start=snapshot();jobs=list(rows);random.Random(231+rep).shuffle(jobs)
 for key in jobs:
  c,v=key.split('/');env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(base/'cache/stores5'/c),'FERROSCRIPT_RUN_FAST_EXIT':'0','FERROSCRIPT_LOAD_PAGES':'2','FERROSCRIPT_LOAD_CPU':'1'}
  env.update({k:'0'if v=='old'else'1'for k in ['FERROSCRIPT_SKIP_FRESH_ZERO','FERROSCRIPT_MAP_LINK_HEADER','FERROSCRIPT_MAP_LINK_NAMES']})
  path=out/(key.replace('/','.')+'.'+str(rep)+'.log')
  result=spawn([str(base/'bin/final5/baseline'),'run',*(['--tiered']if c.endswith('tiered')else[]),str(P[c])],env,3,log=path);assert result['exit']==0
  m=re.search(r'ferroscript-load page 2\s+([\d.]+) ms total\s+([\d.]+) ms user\s+([\d.]+) ms sys\s+([\d.]+) ms minor faults (\d+)',path.read_text());assert m,key
  rows[key].append(dict(zip(['wall_ms','user_ms','sys_ms','minor'],[float(m[1]),float(m[3]),float(m[4]),int(m[5])])))
 load=busy(start['cpu'],snapshot()['cpu']);accepted=load<22;windows.append({'pre':pre,'block_busy':load,'accepted':accepted,'load':os.getloadavg()})
 if not accepted:
  for r in rows.values():r.pop()
  continue
 rep+=1;(out/'receipt.json').write_text(json.dumps({'rows':rows,'windows':windows},indent=2))
print('second-Store phases complete',flush=True)
