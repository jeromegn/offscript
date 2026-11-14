#!/usr/bin/env python3
"""Warm paired file-fault experiments. Profiles and raw receipts stay in target."""
import argparse,hashlib,json,os,pathlib,random,statistics,sys,time,importlib.util
spec=importlib.util.spec_from_file_location('startup_measure_core',pathlib.Path(__file__).resolve().parents[1]/'startup-lazy/measure.py')
core=importlib.util.module_from_spec(spec);spec.loader.exec_module(core)
ROOT,spawn,perf=core.ROOT,core.spawn,core.perf
P={'empty-tiered':ROOT/'docs/startup-lazy/empty.js','page-tiered':ROOT.parent.parent/'shared-bench/page.js','page-native':ROOT.parent.parent/'shared-bench/page.js'}
def main():
 p=argparse.ArgumentParser();p.add_argument('--binary',default='target/startup-faults-round2/bin/baseline');p.add_argument('--label',default='baseline');p.add_argument('--prepare',action='store_true');p.add_argument('--reps',type=int,default=31);p.add_argument('--passes',default='perf,rss,time');p.add_argument('--variants',default='control');p.add_argument('--switch',default='FERROSCRIPT_MAP_LINK_HEADER');p.add_argument('--cases',default=','.join(P));p.add_argument('--stores',type=int,default=1);p.add_argument('--full-teardown',action='store_true');a=p.parse_args()
 os.sched_setaffinity(0,{15});binary=ROOT/a.binary;out=ROOT/'target/startup-faults-round2'/a.label;out.mkdir(parents=True,exist_ok=True)
 x={'binary_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),'cpu':3,'rows':{},'windows':[]};jobs=[]
 for case in a.cases.split(','):
  cache=ROOT/'target/startup-faults-round2/cache'/a.label/case;cache.mkdir(mode=0o700,parents=True,exist_ok=True);os.chmod(cache,0o700)
  for variant in a.variants.split(','):
   env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache)}
   settings={'old':(0,0,0,0),'fresh':(1,0,0,0),'mapped':(1,1,0,0),'all':(1,1,1,0),'populate':(1,1,1,1)}
   basevariant=variant.rstrip('1234')
   if basevariant in settings:
    env.update({k:str(v)for k,v in zip(['FERROSCRIPT_SKIP_FRESH_ZERO','FERROSCRIPT_MAP_LINK_HEADER','FERROSCRIPT_MAP_LINK_NAMES','FERROSCRIPT_POPULATE_LINK_HEADER'],settings[basevariant])})
   elif variant!='default':env[a.switch]='0' if variant=='control' else '1'
   env['FERROSCRIPT_LOAD_PAGES']=variant[-1]if variant[-1:]in['1','2','3','4']else str(a.stores)
   if a.full_teardown:env['FERROSCRIPT_RUN_FAST_EXIT']='0'
   cmd=[str(binary),'run',*(['--tiered']if case.endswith('tiered')else[]),str(P[case])];key=case+'/'+variant
   jobs.append((key,cmd,env));x['rows'][key]={'cache':str(cache),'env':{k:v for k,v in env.items()if k.startswith('FERROSCRIPT_')},'time':[],'perf':[],'rss':[]}
   if a.prepare:
    for i in range(2):assert spawn(cmd,env,3,log=out/(case+'.'+variant+f'.warm{i}.log'))['exit']==0
 if a.prepare:(out/'prepare.json').write_text(json.dumps(x,indent=2));print('prepared',flush=True);raise SystemExit
 path=out/'receipt.json'
 if path.exists():
  old=json.loads(path.read_text());assert old['binary_sha256']==x['binary_sha256']
  for key,row in x['rows'].items():
   for kind in ['time','perf','rss']:
    if kind not in a.passes.split(','):row[kind]=old['rows'][key][kind]
 def cpus():return {b[0]:list(map(int,b[1:9]))for s in open('/proc/stat')if(b:=s.split())and b[0]in['cpu','cpu3','cpu19']}
 def busy(a,b):return 100*(1-(b[3]+b[4]-a[3]-a[4])/(sum(b)-sum(a)))
 def quiet():
  good=0;t=time.monotonic()
  while good<3:
   v=cpus();time.sleep(.25);w=cpus();r={k:busy(z,w[k])for k,z in v.items()};good=good+1 if r['cpu']<20 and r['cpu3']<12 and r['cpu19']<12 else 0
   if time.monotonic()-t>60:print('waiting for quiet',os.getloadavg(),r,flush=True);t=time.monotonic()
 for kind in a.passes.split(','):
  n=0
  while n<a.reps:
   quiet()
   start=cpus();order=jobs.copy();random.Random(991+n).shuffle(order)
   for key,cmd,env in order:
    r=perf(cmd,env,3,out/(key.replace('/','.')+'.perf.tmp'))if kind=='perf'else spawn(cmd,env,3,sample=kind=='rss')
    if kind!='perf':assert r['exit']==0,(key,r)
    x['rows'][key][kind].append(r)
   if kind=='time':
    v=busy(start['cpu'],cpus()['cpu']);x['windows'].append({'accepted':v<22,'busy':v,'load':os.getloadavg()})
    if v>=22:
     for row in x['rows'].values():row[kind].pop()
     continue
   n+=1;path.write_text(json.dumps(x,indent=2))
  print(kind,'finished',os.getloadavg(),flush=True)
if __name__=='__main__':main()
