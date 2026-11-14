#!/usr/bin/env python3
"""Supplement kernel cycles with sampled fault addresses, including read faults.
No load-timing diagnostics (their smaps reads would contaminate attribution).
Latest overlapping MMAP2 wins; anonymous GC/linear/allocator pages remain grouped.
These sampled counts are not an exact census or a kernel-cycle partition.
"""
import argparse,collections,json,os,random,re,subprocess
from measure import ROOT,PROGRAMS
p=argparse.ArgumentParser();p.add_argument('--jitter',action='store_true');a=p.parse_args()
label='fault-mappings-jitter' if a.jitter else 'fault-mappings'
out=ROOT/'target/startup-build'/label;out.mkdir(exist_ok=True)
wrapper=out/'exec.py';wrapper.write_text('import os,sys\npages=bytearray(int(sys.argv[1])*4096)\nfor i in range(0,len(pages),4096):pages[i]=1\nos.execv(sys.argv[2],sys.argv[2:])\n')
os.sched_setaffinity(0,{15});result={};period=257;reps=63
for name in ['empty','page']:
 rows=[];excluded=[]
 for i in range(reps):
  path=out/f'{name}.{i}.data'
  env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(ROOT/f'target/startup-build/cache/kernel-{name}')}
  cmd=[str(ROOT/'target/startup-build/bin/baseline'),'run','--tiered',str(PROGRAMS[name])]
  if a.jitter:cmd=['python3',str(wrapper),str(random.Random(8855+i).randrange(257)),*cmd]
  with (out/f'{name}.{i}.stderr').open('w') as f:
   subprocess.run(['taskset','-c','3','perf','record','-q','-o',str(path),'-e','page-faults','-c',str(period),'-d','--call-graph','dwarf,8192','--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=f,check=True)
  raw=subprocess.check_output(['perf','script','-D','-i',str(path)],text=True,stderr=subprocess.DEVNULL)
  if 'PERF_RECORD_THROTTLE' in raw:excluded.append(i);continue
  text=subprocess.check_output(['perf','script','-i',str(path),'--show-mmap-events','--ns','-F','comm,pid,tid,time,event,ip,sym,dso,addr'],text=True,stderr=subprocess.DEVNULL)
  maps=[];samples=[];current=None
  for line in text.splitlines():
   m=re.search(r'PERF_RECORD_MMAP2 (\d+)/(\d+): \[(0x[0-9a-f]+)\((0x[0-9a-f]+)\).*\]: ([-rwxps]+) (.*)',line)
   if m:maps.append((int(m[3],16),int(m[3],16)+int(m[4],16),m[5],m[6]));current=None;continue
   m=re.match(r'\s*(\S+)\s+(\d+)/(\d+)\s+([\d.]+): page-faults:\s+([0-9a-f]+) (.*)',line)
   if m:
    current=None
    if a.jitter and not m[1].startswith(('baseline','ferroscript-gue','jemalloc_bg_thd')):continue
    addr=int(m[5],16);region=next((v for v in reversed(maps) if v[0]<=addr<v[1]),(0,0,'?','unknown'))
    current={'region':region,'stack':[]};samples.append(current)
   elif line.startswith('\t') and current:current['stack'].append(line.strip())
  regions=collections.Counter();origins=collections.Counter()
  for sample in samples:
   lo,hi,perms,file=sample['region'];stack='\n'.join(sample['stack'])
   if '.lazy-link' in file:region='placed script data (private file)'
   elif '.cwasm' in file:region='native artifact (file)'
   elif file.endswith('/baseline'):region='CLI image'
   elif '/nix/store' in file:region='shared libraries / loader'
   elif '[stack]' in file:region='main stack'
   elif file=='unknown':region='unresolved mapping'
   else:region='anonymous / other'
   if any(s in stack for s in ['_copy_to_iter','copy_page_to_iter']):origin='read destination'
   elif 'ScriptUnit::with_fields' in stack:origin='script metadata / names'
   elif 'lazy::decode' in stack or 'postcard' in stack:origin='descriptor / metadata decode'
   elif '_dl_' in stack:origin='ELF load / relocation'
   elif any(s in stack for s in ['fs_tier0','wasm[']):origin='guest / GC / bytecode'
   elif 'register_module_types' in stack:origin='type registry'
   else:origin='other host / unresolved'
   regions[region]+=1;origins[origin]+=1
  rows.append({'samples':len(samples),'regions':dict(regions),'origins':dict(origins)})
 totals=collections.Counter();origins=collections.Counter()
 for row in rows:totals.update(row['regions']);origins.update(row['origins'])
 result[name]={'period':period,'used':len(rows),'throttled_excluded':excluded,'samples':sum(totals.values()),'sample_regions':dict(totals),'sample_origins':dict(origins),'estimated_faults_per_process':{k:v*period/len(rows) for k,v in totals.items()}}
 print(name,result[name],flush=True)
(ROOT/('docs/startup-lazy/built-faults-jitter.json' if a.jitter else 'docs/startup-lazy/built-faults.json')).write_text(json.dumps(result,indent=2)+'\n')
