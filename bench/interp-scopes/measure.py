#!/usr/bin/env python3
"""Private warm caches, perf user instructions/faults, sampled peak RssAnon."""
import argparse,json,os,re,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--poll-ms',type=float,default=5);p.add_argument('--env',action='append',default=[]);p.add_argument('--binary',required=True);p.add_argument('--label',required=True);p.add_argument('--out',required=True);p.add_argument('--modes',default='interp,tiered,native');p.add_argument('--reps',type=int,default=1);p.add_argument('--timeout',default='300');p.add_argument('--cpu',default='22');p.add_argument('--diagnostic',action='store_true');p.add_argument('--slots',choices=['0','1']);p.add_argument('files',nargs='+');a=p.parse_args()
root=Path('target/interp-scopes/cache')/a.label
# Follow perf's measured child, including the timeout/taskset exec chain. Workers
# are threads and share the CLI's RSS; don't add the same address space twice.
def anon_peak(pid):
 todo=[pid];seen=set();peak=0;hwm=0
 while todo:
  pid=todo.pop()
  if pid in seen:continue
  seen.add(pid)
  try:
   status=Path(f'/proc/{pid}/status').read_text()
   anon=re.search(r'^RssAnon:\s+(\d+)',status,re.M);vm=re.search(r'^VmHWM:\s+(\d+)',status,re.M)
   if anon:peak=max(peak,int(anon[1]))
   if vm:hwm=max(hwm,int(vm[1]))
   todo.extend(map(int,Path(f'/proc/{pid}/task/{pid}/children').read_text().split()))
  except (FileNotFoundError,ProcessLookupError):pass
 return peak,hwm
with open(a.out,'a',buffering=1) as out:
 for mode in a.modes.split(','):
  for f in a.files:
   cache=root/mode/Path(f).name;cache.mkdir(parents=True,exist_ok=True);cache.chmod(0o700)
   env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(cache.resolve()))
   for name in ['FERROSCRIPT_TIER_DETERMINISTIC','FERROSCRIPT_TIER_THRESHOLD','FERROSCRIPT_TIMINGS','FERROSCRIPT_TIER0_SCOPE_STATS','FERROSCRIPT_TIER0_BLOCK_SLOTS']:env.pop(name,None)
   if mode=='interp':env['FERROSCRIPT_TIER_THRESHOLD']='inf'
   if a.diagnostic:env.update(FERROSCRIPT_TIMINGS='1',FERROSCRIPT_TIER0_SCOPE_STATS='1')
   if a.slots is not None:env['FERROSCRIPT_TIER0_BLOCK_SLOTS']=a.slots
   for setting in a.env:
    key,value=setting.split('=',1);env[key]=value
   args=[str(Path(a.binary).resolve()),'run']+(['--tiered'] if mode!='native' else [])+[str(Path(f).resolve())]
   for rep in range(-1,a.reps):
    stats=cache/'perf.txt';stdout=cache/'stdout.txt';stderr=cache/'stderr.txt';start=time.monotonic()
    with stdout.open('w') as output,stderr.open('w') as errors:
     child=subprocess.Popen(['perf','stat','-x,','-e','instructions:u,page-faults,minor-faults,major-faults','-o',str(stats),'--','timeout',a.timeout,'taskset','-c',a.cpu]+args,env=env,stdout=output,stderr=errors)
     rssanon=0;hwm=0
     while True:
      anon,vm=anon_peak(child.pid);rssanon=max(rssanon,anon);hwm=max(hwm,vm)
      done,status,usage=os.wait4(child.pid,os.WNOHANG)
      if done:child.returncode=os.waitstatus_to_exitcode(status);break
      time.sleep(a.poll_ms/1000)
    counters={}
    for line in stats.read_text().splitlines():
     match=re.match(r'^(\d+),,([^,]+),',line)
     if match:counters[match[2]]=int(match[1])
    row=dict(label=a.label,cpu=a.cpu,poll_ms=a.poll_ms,mode=mode,file=f,rep=rep,returncode=child.returncode,counters=counters,rssanon_kib=rssanon,maxrss_kib=usage.ru_maxrss,vmhwm_kib=hwm,wall_seconds=time.monotonic()-start,stdout=stdout.read_text(),diagnostics=[line for line in stderr.read_text().splitlines() if line.startswith('[timings]')],load=Path('/proc/loadavg').read_text().strip())
    if rep>=0 or child.returncode:
     out.write(json.dumps(row)+'\n');print(json.dumps({k:v for k,v in row.items() if k not in ['stdout','diagnostics']}),flush=True)
    if child.returncode:
     print(stderr.read_text()[-4000:],flush=True);raise SystemExit(child.returncode)
