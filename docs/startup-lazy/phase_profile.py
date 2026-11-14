#!/usr/bin/env python3
"""Join low-rate perf samples to diagnostic monotonic phase spans.
Use --map for the required but expensive perf-map observer; compare ELF control.
Leaves and sampled stacks stay in target/. Small summaries are phase evidence,
not precise phase instruction shares. Each invocation records its own stderr.
"""
import argparse,collections,json,os,pathlib,re,subprocess,time
from measure import ROOT,PROGRAMS
p=argparse.ArgumentParser();p.add_argument('--map',action='store_true');p.add_argument('--reps',type=int,default=31);p.add_argument('--reduce',action='store_true');p.add_argument('--programs',default=','.join(PROGRAMS));p.add_argument('--modes',default='tiered,native');p.add_argument('--events',default='instructions,cycles');p.add_argument('--cycles-period',type=int,default=2000003);p.add_argument('--label');a=p.parse_args()
out=ROOT/'target/startup-lazy'/(a.label or ('phase-map-mono' if a.map else 'phase-elf-mono'));out.mkdir(exist_ok=True)
result={}
for name in a.programs.split(','):
 source=PROGRAMS[name]
 for mode in a.modes.split(','):
  key=name+'-'+mode;result[key]={}
  env={**os.environ,'STARTUP_PROBE':'1','FERROSCRIPT_CACHE_DIR':str(ROOT/'target/startup-lazy/cache/final-control'/key)}
  if a.map:env['FERROSCRIPT_PERF_MAP']='1'
  cmd=[str(ROOT/'target/startup-lazy/bin/experiment-final'),'run',*(['--tiered'] if mode=='tiered' else []),str(source)]
  for event,period in [('instructions:u',8000009),('cycles:u',a.cycles_period)]:
   if event.split(':')[0] not in a.events.split(','):continue
   groups=collections.defaultdict(collections.Counter);lost=throttle=samples=0;excluded=[]
   for i in range(a.reps):
    stem=out/f'{key}.{event.split(":")[0]}.{i}';data=stem.with_suffix(stem.suffix+'.data');log=stem.with_suffix(stem.suffix+'.txt')
    if not a.reduce and not (data.exists() and log.exists() and 'sprobe,module metadata and type release,' in log.read_text()):
     for attempt in range(4):
      with log.open('w') as f:r=subprocess.run(['taskset','-c',('2' if a.map else '14'),'perf','record','-q','-o',str(data),'-e',event,'-c',str(period),'--clockid','mono','--user-callchains','--call-graph','dwarf,8192','--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=f)
      if r.returncode==0:break
      (out/'retries.log').open('a').write(f'{key} {event} {i} attempt={attempt} status={r.returncode}\n');time.sleep(.2)
     else:raise RuntimeError(('perf record repeatedly failed',key,event,i))
    spans=[]
    for line in log.read_text().splitlines():
     b=line.split(',')
     if b[0]=='sprobe' and len(b)==9:
      length=int(b[7]);start=int(b[8]);spans.append((start,start+length,b[1]))
    raw=subprocess.run(['perf','script','-D','-i',str(data)],capture_output=True,text=True,check=True).stdout;bad=raw.count('PERF_RECORD_THROTTLE');throttle+=bad;lost+=raw.count('PERF_RECORD_LOST')
    if bad:excluded.append(i);continue
    script=subprocess.run(['perf','script','-G','-i',str(data),'-F','comm,pid,tid,time,event,ip,sym,dso'],capture_output=True,text=True,check=True).stdout
    for line in script.splitlines():
     m=re.match(r'\s*(\S+)\s+(\d+)/(\d+)\s+([\d.]+):\s+\S+:\s+[0-9a-f]+ (.*) \((.*)\)$',line)
     if not m:continue
     t=round(float(m[4])*1e9);matches=[s for s in spans if s[0]<=t<s[1]] if m[1]=='ferroscript-gue' else []
     group=min(matches,key=lambda s:s[1]-s[0])[2] if matches else 'outside recorded spans'
     groups[group][m[5]]+=1;samples+=1
   result[key][event]={'period':period,'samples':samples,'throttle_records':throttle,'lost_records':lost,'excluded_throttled_runs':excluded,'included_runs':a.reps-len(excluded),'phases':{g:{'samples':sum(c.values()),'top_leaves':c.most_common(8)} for g,c in groups.items()}}
  (out/'summary.json').write_text(json.dumps(result,indent=2));print(key,flush=True)
