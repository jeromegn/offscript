#!/usr/bin/env python3
"""Validate clean identity and Module-retention diagnostics against their control."""
import json,os,resource,subprocess
from measure import ROOT,PROGRAMS
resource.setrlimit(resource.RLIMIT_STACK,(16<<20,resource.getrlimit(resource.RLIMIT_STACK)[1]));out={}
def normalize(s):
 lines=[]
 for line in s.splitlines():
  if line.startswith('BENCH '):
   x=json.loads(line[6:]);x.pop('init',None);x.pop('setup',None);line='BENCH '+json.dumps(x,sort_keys=True)
  lines.append(line)
 return '\n'.join(lines)
for label,binary in [('entry-paired','experiment-entry'),('retain-paired','experiment-final'),('reflection-paired','experiment-reflection')]:
 receipt=json.load(open(ROOT/'target/startup-lazy'/label/'receipt.json'));rows={}
 for key,row in receipt['rows'].items():
  program,variant=key.split('/');name,mode=program.split('-');cmd=['taskset','-c','12',str(ROOT/'target/startup-lazy/bin'/binary),'run',*(['--tiered'] if mode=='tiered' else []),str(PROGRAMS[name])]
  r=subprocess.run(cmd,env={**os.environ,'FERROSCRIPT_CACHE_DIR':row['cache'],**row['env']},capture_output=True,text=True,timeout=180);assert r.returncode==0,(key,r.stderr);rows[key]={'exit':r.returncode,'normalized_stdout':normalize(r.stdout),'stderr':r.stderr}
 for key,row in rows.items():assert row['normalized_stdout']==rows[key.split('/')[0]+'/control']['normalized_stdout'],key
 out[label]=rows
(ROOT/'docs/startup-lazy/verification-extra.json').write_text(json.dumps(out,indent=2));print('all',sum(map(len,out.values())),'extra comparisons match')
