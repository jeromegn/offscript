#!/usr/bin/env python3
"""Paired startup elisions and controls; all exits, times and source hashes kept.
--prepare does cold compilation only. --passes time,perf,rss runs paired warm passes.
CLI fast exit is a diagnostic; it bypasses destructors after guest completion.
"""
import argparse,hashlib,json,os,pathlib,random,resource,statistics,subprocess,time
from measure import ROOT,PROGRAMS,spawn,perf
p=argparse.ArgumentParser();p.add_argument('--binary',default='target/startup-lazy/bin/experiment-final');p.add_argument('--cache-prefix',default='final');p.add_argument('--prepare',action='store_true');p.add_argument('--passes',default='time,perf,rss');p.add_argument('--reps',type=int,default=21);p.add_argument('--programs',default=','.join(PROGRAMS));p.add_argument('--modes',default='tiered,native');p.add_argument('--variants',default='control,no-teardown,no-bg,main-thread,encoded,populate-code,populate-placed,populate-gc512,populate-gc4,read-buffer,provided-sha,skip-web');p.add_argument('--label',default='paired');p.add_argument('--quiet',action='store_true');p.add_argument('--cpu',type=int,default=3);a=p.parse_args()
binary=ROOT/a.binary;out=ROOT/'target/startup-lazy'/a.label;out.mkdir(parents=True,exist_ok=True)
os.sched_setaffinity(0,{15});soft,hard=resource.getrlimit(resource.RLIMIT_STACK);resource.setrlimit(resource.RLIMIT_STACK,(16<<20,hard))
variants={'control':{},'retain-modules':{'STARTUP_REUSE_MODULES':'1'},'no-teardown':{'STARTUP_FAST_EXIT':'1'},'no-bg':{'_RJEM_MALLOC_CONF':'background_thread:false'},'main-thread':{'STARTUP_MAIN_THREAD':'1'},
 'encoded':{'STARTUP_ENCODED_DESCRIPTORS':'1'},'populate-code':{'STARTUP_PREFAULT_CODE':'all'},'populate-placed':{'STARTUP_PREFAULT_PLACED':'1'},
 'populate-gc512':{'STARTUP_PREFAULT_GC':str(512<<10)},'populate-gc4':{'STARTUP_PREFAULT_GC':str(4<<20)},'read-buffer':{'STARTUP_PREFAULT_READ_BUFFER':'1'},
 'defer-source-id':{'STARTUP_DEFER_SOURCE_ID':'1'},'provided-entry':{},'provided-sha':{},'skip-web':{'STARTUP_SKIP_INSTALL':'fs_web_exc_install,fs_web_evt_install,fs_web_abort_install,fs_web_b64_install,fs_web_clone_install'}}
selected={k:variants[k] for k in a.variants.split(',')};jobs=[]
receipt={'binary_sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),'cpu':a.cpu,'stack_bytes':16<<20,'date':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'loads':{},'rows':{},'quiet_checks':[]}
for name in a.programs.split(','):
 for mode in a.modes.split(','):
  key=name+'-'+mode
  for variant,base in selected.items():
   overrides=base.copy()
   if variant=='provided-sha':overrides['STARTUP_PROVIDED_SHA256']=hashlib.sha256(PROGRAMS[name].read_bytes()).hexdigest()
   cache_label=a.cache_prefix+'-'+variant if variant in ['skip-web','provided-sha'] else a.cache_prefix+'-control'
   cache=ROOT/'target/startup-lazy/cache'/cache_label/key;cache.mkdir(mode=0o700,parents=True,exist_ok=True);os.chmod(cache,0o700)
   if variant=='provided-entry':
    from identity import read_identity
    if mode=='tiered':overrides['STARTUP_ENTRY_IDENTITY']=read_identity(cache)
    else:overrides['STARTUP_ENTRY_SOURCE_SHA256']=hashlib.sha256(PROGRAMS[name].read_bytes()).hexdigest()
   env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache),**overrides}
   cmd=[str(binary),'run',*(['--tiered'] if mode=='tiered' else []),str(PROGRAMS[name])]
   jobkey=key+'/'+variant;receipt['rows'][jobkey]={'program':key,'variant':variant,'env':overrides,'cache':str(cache),'time':[],'perf':[],'rss':[]};jobs.append((jobkey,cmd,env))
   if a.prepare and (variant=='control' or variant in ['skip-web','provided-sha']):
    r=spawn(cmd,env,a.cpu,log=out/(key+'.'+variant+'.warmup.log'));receipt['rows'][jobkey]['discarded']=r
    if r['exit']:raise RuntimeError((jobkey,r))
    spawn(cmd,env,a.cpu)
if a.prepare:
 (out/'prepare.json').write_text(json.dumps(receipt,indent=2));print('prepared',len(jobs),flush=True);raise SystemExit
path=out/'receipt.json'
if path.exists():
 old=json.loads(path.read_text())
 if old.get('binary_sha256')==receipt['binary_sha256']:
  for key,row in receipt['rows'].items():
   for kind in ['time','perf','rss']:
    if kind not in a.passes.split(','):row[kind]=old['rows'].get(key,{}).get(kind,[])
  receipt['loads']=old.get('loads',{})

def cpu_sample():
 return {b[0]:list(map(int,b[1:9])) for s in open('/proc/stat') if (b:=s.split()) and b[0] in ['cpu',f'cpu{a.cpu}',f'cpu{a.cpu+16}']}
def quiet():
 count=0;started=time.monotonic()
 while count<3:
  x=cpu_sample();time.sleep(.25);y=cpu_sample();busy={k:100*(1-(y[k][3]+y[k][4]-v[3]-v[4])/(sum(y[k])-sum(v))) for k,v in x.items()}
  good=busy['cpu']<20 and all(v<12 for k,v in busy.items() if k!='cpu')
  count=count+1 if good else 0
  if time.monotonic()-started>60:
   print('waiting for quiet',os.getloadavg(),busy,flush=True);started=time.monotonic()
 receipt['quiet_checks'].append({'load':os.getloadavg(),'busy_percent':busy})
for kind in a.passes.split(','):
 receipt['loads'][kind]={'start':os.getloadavg()}
 i=0;attempt=0
 while i<a.reps:
  attempt+=1
  if a.quiet and kind=='time':quiet()
  window_start=cpu_sample()
  # Keep all variants of a program adjacent; shuffle variants and programs.
  groups={}
  for job in jobs:groups.setdefault(job[0].split('/')[0],[]).append(job)
  keys=list(groups);random.Random(992+i).shuffle(keys)
  for key in keys:
   order=groups[key];random.Random(133+i).shuffle(order)
   for jobkey,cmd,env in order:
    if kind=='perf':r=perf(cmd,env,a.cpu,out/(jobkey.replace('/','.')+'.perf.tmp'))
    else:r=spawn(cmd,env,a.cpu,sample=(kind=='rss'))
    if kind!='perf' and r['exit']:raise RuntimeError((jobkey,r))
    receipt['rows'][jobkey][kind].append(r)
  window_end=cpu_sample()
  if a.quiet and kind=='time':
   before,after=window_start['cpu'],window_end['cpu'];busy=100*(1-(after[3]+after[4]-before[3]-before[4])/(sum(after)-sum(before)))
   receipt.setdefault('timed_windows',[]).append({'accepted':busy<22,'host_busy_percent':busy,'load':os.getloadavg()})
   if busy>=22:
    for row in receipt['rows'].values():row[kind].pop()
    print('rejected busy timed window',busy,flush=True);continue
  i+=1
  path.write_text(json.dumps(receipt,indent=2))
 receipt['loads'][kind]['end']=os.getloadavg();path.write_text(json.dumps(receipt,indent=2));print(kind,'finished',os.getloadavg(),flush=True)
for key,row in receipt['rows'].items():
 print(key,{k:({field:statistics.median(x[field] for x in row[k]) for field in ['wall_ms','user_ms','sys_ms','minor']} if k!='perf' else {'instructions':statistics.median(x['instructions:u'] for x in row[k])}) for k in a.passes.split(',')},flush=True)
