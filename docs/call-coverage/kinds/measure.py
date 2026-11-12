#!/usr/bin/env python3
"""DIRECT_ROOT points to an output directory with bin/{baseline,previous,after,candidate}; candidate is an alias of after. Usage: measure.py MODE LABEL... ."""
import pathlib,subprocess,os,json,time,hashlib,sys,shutil
R=pathlib.Path(os.environ.get('DIRECT_ROOT', str(pathlib.Path(__file__).resolve().parent))).resolve()
mode=sys.argv[1]; labels=sys.argv[2:] or ['baseline','previous','candidate']; reps=int(os.environ.get('DIRECT_REPS','5'))
names=os.environ.get('DIRECT_WORKLOADS','zoo-richards zoo-deltablue tooling-acorn app-objects app-classes app-functional app-json app-text app-vdom app-mapset tooling-prettier zoo-raytrace zoo-navier-stokes').split()
if mode=='feedback': names=['zoo-richards','app-objects','tooling-acorn']
if mode=='page':names=['page']
bins={x:R/'bin'/('pull' if x=='pull-off' else 'candidate' if x in ['off','full'] else x) for x in labels}
rows=[];out=R/(mode+'-'+ '-'.join(labels)+'.json');info={'mode':mode,'binaries':{k:{'path':str(v),'sha256':hashlib.sha256(v.read_bytes()).hexdigest()} for k,v in bins.items()},'runs':rows,'uptime_start':subprocess.check_output(['uptime'],text=True).strip()}
def run(n,k,v,tag,perf=False):
 cache=R/'cache'/f'{n}-{mode}-{k}-{info["binaries"][k]["sha256"][:12]}'; cache.mkdir(parents=True,mode=0o700,exist_ok=True);cache.chmod(0o700)
 seed=R/'seed'/f'{mode}-{k}-{info["binaries"][k]["sha256"][:12]}'; seed.mkdir(parents=True,mode=0o700,exist_ok=True)
 runtime=cache/'runtimes';runtime.mkdir(mode=0o700,exist_ok=True);runtime.chmod(0o700)
 for f in seed.glob('runtime-*'):
  if not (runtime/f.name).exists():shutil.copyfile(f,runtime/f.name);(runtime/f.name).chmod(0o600)
 env=os.environ.copy();env.pop('FERROSCRIPT_TIER_THRESHOLD',None);env.pop('FERROSCRIPT_DIRECT_CALL_FULL',None);env.pop('FERROSCRIPT_DIRECT_CALL_STATS',None);env.update(FERROSCRIPT_CACHE_DIR=str(cache),FERROSCRIPT_TIER_DETERMINISTIC='1',FERROSCRIPT_TIER_SETTLE_MS='1000',FERROSCRIPT_DIRECT_CALLS='0' if k in ['off'] else '1')
 if k=='pull-off':env['FERROSCRIPT_DIRECT_CALL_PULL']='0'
 if k in ['construct-off','guardtotals']:env['FERROSCRIPT_DIRECT_CALL_CONSTRUCT']='0'
 if k=='full':env['FERROSCRIPT_DIRECT_CALL_FULL']='1'
 if mode=='feedback':env['FERROSCRIPT_TIER_THRESHOLD']='inf'
 if mode in ['stats','counts','profile']:env['FERROSCRIPT_TIER_STATS']='1'
 if mode=='counts':env['FERROSCRIPT_DIRECT_CALL_STATS']='1'
 if mode=='profile':env['FERROSCRIPT_DIRECT_CALL_PROFILE']='1'
 if mode=='stats' and tag.isdigit():
  for p in (cache/'runtimes').glob('*'):
   if '-T' in p.name and p.suffix in ['.tier','.tierindex']:p.unlink()
 source='/data/ferro-agents/shared-bench/page.js' if n=='page' else f'/data/ferro-agents/shared-bench/wl/{n}.{v}.js'
 log=R/'logs'/f'{mode}-{n}-{k}-{tag}-{v}.log';csv=log.with_suffix('.csv')
 cmd=['taskset','-c',os.environ.get('DIRECT_CPU','14'),str(bins[k]),'run']+([] if mode=='native' else ['--tiered'])+[source]
 if perf:cmd=['perf','stat','-x,','-e','instructions:u,cycles:u','-o',str(csv),'--']+cmd
 cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=8G','-p','MemorySwapMax=0','--','timeout','240']+cmd
 t=time.monotonic()
 with log.open('w') as f:p=subprocess.run(cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
 r=dict(name=n,label=k,variant=v,tag=tag,returncode=p.returncode,seconds=time.monotonic()-t,log=str(log),cache=str(cache));rows.append(r)
 if perf and csv.exists():
  for line in csv.read_text().splitlines():
   z=line.split(',')
   if len(z)>2 and z[2] in ['instructions:u','cycles:u']:r[z[2].split(':')[0]]=int(z[0])
 if mode in ['stats','counts','profile']:
  r['events']={}
  for line in log.read_text().splitlines():
   if line.startswith('ferroscript-') and ': {' in line:
    name,data=line.split(': ',1);r['events'].setdefault(name,[]).append(json.loads(data))
 out.write_text(json.dumps(info,indent=2)+'\n');print(json.dumps({a:b for a,b in r.items() if a!='events'}),flush=True)
 for f in runtime.glob('runtime-*'):
  if not (seed/f.name).exists() and f.suffix in ['.cwasm','.wasm','.manifest']:shutil.copyfile(f,seed/f.name);(seed/f.name).chmod(0o600)
 if p.returncode:raise RuntimeError(log.read_text()[-3000:])
for n in names:
 variants=['n'] if mode in ['page','stats','counts','profile'] else ['0','n']
 for k in labels:
  for v in variants:
   run(n,k,v,'cold')
   if mode not in ['stats','counts','profile']:run(n,k,v,'warm')
 for rep in range(1 if mode in ['counts','profile'] else reps):
  order=labels[rep%len(labels):]+labels[:rep%len(labels)]
  for k in order:
   for v in variants if rep%2==0 else variants[::-1]:run(n,k,v,str(rep),mode not in ['stats','counts','profile'])
info['uptime_end']=subprocess.check_output(['uptime'],text=True).strip();out.write_text(json.dumps(info,indent=2)+'\n')
