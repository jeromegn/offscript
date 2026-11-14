#!/usr/bin/env python3
"""Measure the source-scoped library API. Precompute digests outside the child."""
import argparse,hashlib,json,os,pathlib,random,statistics,time
from measure import ROOT,PROGRAMS,spawn,perf
p=argparse.ArgumentParser();p.add_argument('--binary',default='target/startup-build/bin/startup_identity3');p.add_argument('--label',default='identity3');p.add_argument('--cache-prefix',default='identity3');p.add_argument('--prepare',action='store_true');p.add_argument('--reps',type=int,default=71);p.add_argument('--passes',default='perf,rss,time');a=p.parse_args()
os.sched_setaffinity(0,{15});out=ROOT/'target/startup-build'/a.label;out.mkdir(exist_ok=True);binary=ROOT/a.binary;x={'binary_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),'cpu':3,'rows':{},'loads':{},'quiet_checks':[]};jobs=[]
for name in ['empty','page']:
 source=PROGRAMS[name];digest=out/(name+'.sha256');digest.write_bytes(hashlib.sha256(source.read_bytes()).digest())
 cache=ROOT/'target/startup-build/cache'/a.cache_prefix/name;cache.mkdir(mode=0o700,parents=True,exist_ok=True)
 for variant in ['control','supplied','disabled']:
  env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache)}
  if variant=='disabled':env['FERROSCRIPT_SOURCE_IDENTITY']='0'
  cmd=[str(binary),str(source),*([str(digest)] if variant!='control' else [])];key=name+'-'+variant;x['rows'][key]={'time':[],'perf':[],'rss':[]};jobs.append((key,cmd,env))
  if a.prepare:
   for i in range(2):assert spawn(cmd,env,12,log=out/(key+f'.warm{i}.log'))['exit']==0
if a.prepare:print('prepared',flush=True);raise SystemExit
path=out/'receipt.json'
if path.exists():
 old=json.load(open(path));assert old['binary_sha256']==x['binary_sha256']
 for key,row in x['rows'].items():
  for kind in ['time','perf','rss']:
   if kind not in a.passes.split(','):row[kind]=old['rows'][key][kind]
def cpus():return {b[0]:list(map(int,b[1:9])) for line in open('/proc/stat') if (b:=line.split()) and b[0] in ['cpu','cpu3','cpu19']}
def busy(a,b):return 100*(1-(b[3]+b[4]-a[3]-a[4])/(sum(b)-sum(a)))
def quiet():
 good=0
 while good<3:
  v=cpus();time.sleep(.25);w=cpus();r={k:busy(a,w[k]) for k,a in v.items()};good=good+1 if r['cpu']<20 and r['cpu3']<12 and r['cpu19']<12 else 0
 x['quiet_checks'].append({'load':os.getloadavg(),'busy':r})
for kind in a.passes.split(','):
 x['loads'][kind]={'start':os.getloadavg()};i=0
 while i<a.reps:
  if kind=='time':quiet()
  v=cpus();order=jobs.copy();random.Random(123+i).shuffle(order)
  for key,cmd,env in order:
   r=perf(cmd,env,3,out/(key+'.perf.tmp')) if kind=='perf' else spawn(cmd,env,3,sample=kind=='rss')
   if kind!='perf':assert r['exit']==0,(key,r)
   x['rows'][key][kind].append(r)
  w=cpus();percent=busy(v['cpu'],w['cpu'])
  if kind=='time':
   x.setdefault('timed_windows',[]).append({'accepted':percent<22,'host_busy_percent':percent,'load':os.getloadavg()})
   if percent>=22:
    for r in x['rows'].values():r[kind].pop()
    continue
  i+=1;path.write_text(json.dumps(x,indent=2))
 x['loads'][kind]['end']=os.getloadavg();path.write_text(json.dumps(x,indent=2));print(kind,os.getloadavg(),flush=True)
