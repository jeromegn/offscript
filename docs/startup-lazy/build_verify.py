#!/usr/bin/env python3
"""Compare actual production A/B outputs; only benchmark clocks are excluded."""
import json,os,resource,subprocess
from measure import ROOT,PROGRAMS
PROGRAMS.update({'babel':ROOT.parent.parent/'shared-bench/wl/tooling-babel-parser.0.js','terser':ROOT.parent.parent/'shared-bench/wl/tooling-terser.0.js'})
resource.setrlimit(resource.RLIMIT_STACK,(16<<20,resource.getrlimit(resource.RLIMIT_STACK)[1]))
def normalize(text):
 lines=[]
 for line in text.splitlines():
  if line.startswith('BENCH '):
   data=json.loads(line[6:]);data.pop('init',None);data.pop('setup',None)
   line='BENCH '+json.dumps(data,sort_keys=True)
  lines.append(line)
 return '\n'.join(lines)
outputs={}
for cohort,binary in [('final3','final3'),('final3-native','final3')]:
 rows=json.load(open(ROOT/f'target/startup-build/{cohort}/prepare.json'))['rows']
 for key,row in rows.items():
  name,mode=row['program'].rsplit('-',1)
  cmd=['taskset','-c','12',str(ROOT/f'target/startup-build/bin/{binary}'),'run',*(['--tiered'] if mode=='tiered' else []),str(PROGRAMS[name])]
  r=subprocess.run(cmd,env={**os.environ,'FERROSCRIPT_CACHE_DIR':row['cache'],**row['env']},capture_output=True,timeout=240)
  assert r.returncode==0,(key,r.stderr)
  outputs[key]={'status':r.returncode,'stdout':normalize(r.stdout.decode()),'stderr':r.stderr.decode()}
 for key in rows:assert outputs[key]==outputs[key.rsplit('/',1)[0]+'/control'],key
binary=ROOT/'target/startup-build/bin/startup_identity3'
for name in ['empty','page']:
 for variant in ['control','supplied','disabled']:
  folder=ROOT/'target/startup-build/identity3';env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(ROOT/f'target/startup-build/cache/identity3/{name}')}
  if variant=='disabled':env['FERROSCRIPT_SOURCE_IDENTITY']='0'
  r=subprocess.run(['taskset','-c','12',str(binary),str(PROGRAMS[name]),*([str(folder/(name+'.sha256'))] if variant!='control' else [])],env=env,capture_output=True,timeout=240)
  key=name+'/'+variant;assert r.returncode==0,(key,r.stderr)
  outputs['api/'+key]={'status':r.returncode,'stdout':normalize(r.stdout.decode()),'stderr':r.stderr.decode()}
  assert outputs['api/'+key]==outputs['api/'+name+'/control'],key
(ROOT/'docs/startup-lazy/built-verification.json').write_text(json.dumps(outputs,indent=2)+'\n')
print(len(outputs),'statuses, normalized stdout and stderr match')
