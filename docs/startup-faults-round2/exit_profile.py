#!/usr/bin/env python3
"""Secondary CPU-clock profile for thread/process exit; no measured wall time."""
import os,subprocess,pathlib,collections,re,json
from measure import ROOT,P
os.sched_setaffinity(0,{15});base=ROOT/'target/startup-faults-round2';out=base/'exit-clock';out.mkdir(exist_ok=True);results={}
for case,source in P.items():
 env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(base/'cache/final5'/case)}
 counts=collections.Counter();examples={};tot=0
 for n in range(41):
  stem=out/(case+'.'+str(n));cmd=['taskset','-c','3',str(base/'bin/final5/baseline'),'run',*(['--tiered']if case.endswith('tiered')else[]),str(source)]
  if not pathlib.Path(str(stem)+'.txt').exists():
   subprocess.run(['perf','record','-q','-m','128','-o',str(stem)+'.data','-e','cpu-clock:k','-F','2000','-g','--',*cmd],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True)
   text=subprocess.check_output(['perf','script','-i',str(stem)+'.data','-F','comm,pid,tid,time,event,ip,sym,dso'],text=True,stderr=subprocess.DEVNULL)
   pathlib.Path(str(stem)+'.txt').write_text(text)
  else:text=pathlib.Path(str(stem)+'.txt').read_text()
  for block in text.split('\n\n'):
   if not re.match(r'\s*(baseline|ferroscript-gue|jemalloc_bg_thd)\s',block):continue
   tot+=1
   if 'bprm_exec'in block or'load_elf'in block:kind='exec transition'
   elif any(k in block for k in ['exit_mmap','do_exit','do_group_exit','sys_exit_group']):kind='sampled thread exit (tail incomplete)'
   elif any(k in block for k in ['zap_pte_range','unmap_vmas']):kind='ordinary unmapping / fixed replacement'
   else:kind='other kernel'
   counts[kind]+=1
   if kind=='sampled thread exit (tail incomplete)' and kind not in examples:examples[kind]=block[:5000]
 results[case]={'runs':41,'sample_period_ms':0.5,'samples':dict(counts),'sampled_cpu_ms':{k:v*.5/41 for k,v in counts.items()},'example_exit_stack':examples}
 print(case,dict(counts),flush=True)
(ROOT/'docs/startup-faults-round2/exit-clock.json').write_text(json.dumps(results,indent=2)+'\n')
