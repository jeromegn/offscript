#!/usr/bin/env python3
"""Check each diagnostic elision's stdout+status against the same binary's control."""
import json,os,pathlib,resource,subprocess
from measure import ROOT,PROGRAMS
x=json.load(open(ROOT/'target/startup-lazy/paired/prepare.json'));out={}
resource.setrlimit(resource.RLIMIT_STACK,(16<<20,resource.getrlimit(resource.RLIMIT_STACK)[1]))
for key,row in x['rows'].items():
 program,variant=key.split('/');name,mode=program.split('-');binary=str(ROOT/'target/startup-lazy/bin/experiment-final')
 cmd=['taskset','-c','3',binary,'run',*(['--tiered'] if mode=='tiered' else []),str(PROGRAMS[name])]
 r=subprocess.run(cmd,env={**os.environ,'FERROSCRIPT_CACHE_DIR':row['cache'],**row['env']},stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=240)
 out[key]={'status':r.returncode,'stdout':r.stdout.decode(),'stderr':r.stderr.decode()}
 if r.returncode:raise RuntimeError((key,out[key]))
 controls={k.split('/')[0]:v for k,v in out.items() if k.endswith('/control')}
def normalize(text):
 lines=[]
 for line in text.splitlines():
  if line.startswith('BENCH '):
   data=json.loads(line[6:]);data.pop('init',None);data.pop('setup',None);line='BENCH '+json.dumps(data,sort_keys=True)
  lines.append(line)
 return '\n'.join(lines)
for key,row in out.items():
 row['normalized_stdout']=normalize(row['stdout'])
 if row['normalized_stdout']!=normalize(controls[key.split('/')[0]]['stdout']):raise RuntimeError(('stdout mismatch',key,row))
(ROOT/'docs/startup-lazy/verification.json').write_text(json.dumps(out,indent=2));print('all',len(out),'normalized stdout and exit codes match (BENCH init/setup clocks excluded)')
