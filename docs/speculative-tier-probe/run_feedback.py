import os,sys,subprocess,pathlib,time,json,hashlib
root=pathlib.Path.cwd(); out=root/'target/spec-probe'; wl=pathlib.Path('/data/ferro-agents/shared-bench/wl')
names='app-objects app-classes app-functional app-json app-text app-vdom app-mapset tooling-acorn tooling-prettier zoo-richards zoo-raytrace zoo-deltablue zoo-navier-stokes page'.split()
binary_tag=hashlib.sha256((out/'bin/counters').read_bytes()).hexdigest()[:12]
records=[]
for name in names:
 cache=out/'cache'/f'{name}-counters-{binary_tag}';cache.mkdir(parents=True,exist_ok=True,mode=0o700);cache.chmod(0o700)
 for variant in (['n','n','0'] if name!='page' else ['n','n']):
  dest=out/'counts'/name/variant;dest.mkdir(parents=True,exist_ok=True)
  env=os.environ.copy();env.update(FERROSCRIPT_CACHE_DIR=str(cache),FERROSCRIPT_SPEC_PROBE_DIR=str(dest),FERROSCRIPT_TIER_THRESHOLD='inf')
  path=wl/f'{name}.{variant}.js' if name!='page' else pathlib.Path('/data/ferro-agents/shared-bench/page.js')
  log=out/'logs'/f'feedback-{name}-{variant}.log'
  start=time.time()
  with log.open('w') as f:r=subprocess.run(['timeout','240',str(out/'bin/counters'),'run','--tiered',str(path)],env=env,stdout=f,stderr=subprocess.STDOUT)
  ok=r.returncode==0 and (dest/'feedback.json').exists()
  record=dict(name=name,variant=variant,ok=ok,seconds=time.time()-start,returncode=r.returncode)
  records.append(record);print(json.dumps(record),flush=True)
  if not ok:print(log.read_text()[-5000:],flush=True);break
(out/'feedback-runs.json').write_text(json.dumps(records,indent=2))
