#!/usr/bin/env python3
"""Alternating candidate/reference perf instructions for scripts without Intl use."""
import argparse,json,pathlib,re,statistics,subprocess,tempfile
p=argparse.ArgumentParser();p.add_argument('--offscript',required=True);p.add_argument('--reference',required=True);p.add_argument('--out',required=True);p.add_argument('--repeats',type=int,default=10);a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[3];results={}
with tempfile.TemporaryDirectory(dir=root/'target',prefix='intl-parts-presence-') as tmp:
 empty=pathlib.Path(tmp)/'empty.js';empty.write_text('')
 for name,script in [('empty',empty),('page',pathlib.Path('/data/ferro-agents/shared-bench/page.js'))]:
  binaries={'candidate':a.offscript,'reference':a.reference};samples={k:[] for k in binaries};outputs={}
  for key,binary in binaries.items():
   for n in range(2):outputs[key]=subprocess.run([binary,'run',str(script)],capture_output=True,text=True,check=True,timeout=600).stdout
  if len(set(outputs.values()))!=1:raise RuntimeError('different output: '+repr(outputs))
  for n in range(a.repeats):
   for key in (['reference','candidate'] if n%2==0 else ['candidate','reference']):
    r=subprocess.run(['taskset','-c','2','perf','stat','-x,','-e','instructions:u','--',binaries[key],'run',str(script)],capture_output=True,text=True,check=True,timeout=600)
    m=re.search(r'(?m)^(\d+),,instructions:u,',r.stderr)
    if not m:raise RuntimeError(r.stderr)
    samples[key].append(int(m[1]))
  median={k:statistics.median(v) for k,v in samples.items()};ratios=[x/y for x,y in zip(samples['candidate'],samples['reference'])]
  results[name]={'samples':samples,'median':median,'median_change_percent':100*(median['candidate']/median['reference']-1),'paired_changes_percent':[100*(r-1) for r in ratios],'output':outputs['candidate']}
  print(name,results[name]['median_change_percent'],flush=True)
pathlib.Path(a.out).write_text(json.dumps(results,indent=2)+'\n')
