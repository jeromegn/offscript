from pathlib import Path
import subprocess,os,json,shutil,time
r=Path(__file__).resolve().parent
names='app-objects app-classes app-functional app-json app-text app-vdom app-mapset tooling-acorn tooling-prettier zoo-richards zoo-raytrace zoo-deltablue zoo-navier-stokes'.split()
seed=r/'census-flags-seed';seed.mkdir(exist_ok=True,mode=0o700)
for name in names:
 cache=r/'cache'/('census-flags-'+name);cache.mkdir(exist_ok=True,mode=0o700);cache.chmod(0o700)
 runtime=cache/'runtimes';runtime.mkdir(exist_ok=True,mode=0o700);runtime.chmod(0o700)
 for p in seed.glob('runtime-*'):
  q=runtime/p.name
  if not q.exists():shutil.copyfile(p,q);q.chmod(0o600)
 out=r/(name+'-census.json');log=r/'logs'/('census-'+name+'.log')
 env=os.environ.copy();env.update(FERROSCRIPT_CACHE_DIR=str(cache),FERROSCRIPT_CALL_CENSUS=str(out),FERROSCRIPT_TIER_THRESHOLD='inf',FERROSCRIPT_DIRECT_CALLS='0')
 cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=8G','-p','MemorySwapMax=0','--','timeout','240','taskset','-c','14',str(r/'bin/census'),'run','--tiered','/data/ferro-agents/shared-bench/wl/'+name+'.n.js']
 for rep in range(2):
  with log.open('w') as f:p=subprocess.run(cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
  if p.returncode:raise RuntimeError(log.read_text()[-3000:])
 for p in runtime.glob('runtime-*'):
  q=seed/p.name
  if not q.exists():shutil.copyfile(p,q);q.chmod(0o600)
 data=json.loads(out.read_text());kinds={f['id']:f['kind'] for f in data['functions']};rows=data['rows'];allcalls=sum(x['count'] for x in rows)
 result={'name':name,'total':allcalls}
 for kind in ['arrow','construct','super','ordinary']:
  selected=[x for x in rows if x['poly']==0 and ((x['opcode'] in [63,89]) if kind=='construct' else (x['opcode'] in [133,134,139,140]) if kind=='super' else (x['opcode'] not in [63,89,133,134,139,140] and x['arrow']==(kind=='arrow')))]
  result[kind]={'sites':len(selected),'calls':sum(x['count'] for x in selected)}
 print(json.dumps(result),flush=True)
