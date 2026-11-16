#!/usr/bin/env python3
"""Compare the same currency parts workload before/after interval sweeping."""
import argparse,json,pathlib,re,subprocess,tempfile,statistics
p=argparse.ArgumentParser();p.add_argument('--before',required=True);p.add_argument('--after',required=True);p.add_argument('--out',required=True);a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[3];result={}
with tempfile.TemporaryDirectory(dir=root/'target',prefix='intl-large-parts-') as tmp:
 for digits in (500,5000):
  scripts={}
  for n in (0,5):
   path=pathlib.Path(tmp)/f'parts-{digits}-{n}.js';path.write_text(f'const x=BigInt("1"+"0".repeat({digits-1}));const f=new Intl.NumberFormat("en-US",{{style:"currency",currency:"USD"}});let total=0;for(let i=0;i<{n};i++)total+=f.formatToParts(x).length;print(total);\n');scripts[n]=path
  counts={label:{str(n):[] for n in scripts} for label in ('before','after')}
  for label in counts:
   exe=getattr(a,label)
   for path in scripts.values():subprocess.run([exe,'run',str(path)],stdout=subprocess.DEVNULL,check=True,timeout=180)
  for repeat in range(3):
   for n,path in scripts.items():
    for label in ('before','after'):
     r=subprocess.run(['taskset','-c','2','perf','stat','-x,','-e','instructions:u','--',getattr(a,label),'run',str(path)],capture_output=True,text=True,check=True,timeout=180)
     match=re.search(r'(?m)^(\d+),,instructions:u,',r.stderr)
     if not match:raise RuntimeError(r.stderr)
     counts[label][str(n)].append(int(match[1]))
  costs={label:(statistics.median(v['5'])-statistics.median(v['0']))/5 for label,v in counts.items()}
  result[str(digits)]={'samples':counts,'instructions_per_call':costs}
pathlib.Path(a.out).write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result,indent=2))
