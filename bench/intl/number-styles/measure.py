#!/usr/bin/env python3
"""Run under the task's foreground scope. Counts whole-process instructions.
Subtract 0-call from 1-call, and 999-call from 1000-call to separate startup.
"""
import argparse, json, pathlib, re, subprocess, tempfile
p=argparse.ArgumentParser();p.add_argument('offscript');p.add_argument('--out',required=True);p.add_argument('--styles',default='decimal,percent,currency,unit');a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[3]
results={}
with tempfile.TemporaryDirectory(dir=root/'target',prefix='intl-number-measure-') as tmp:
 for style in a.styles.split(','):
  options={'style':'unit' if style in ('byte','compound','range') else style}
  if style=='byte': options['unit']='byte'
  if style in ('compound','range'): options['unit']='byte-per-second'
  if style=='currency': options['currency']='USD'
  if style=='unit': options['unit']='kilometer'
  counts={}
  operation='formatRange(1234.5,2345.6)' if style=='range' else 'format(1234.5)'
  for n in (0,1,999,1000,10000):
   script=pathlib.Path(tmp)/f'{style}-{n}.js'
   script.write_text(f'const nf = new Intl.NumberFormat("en-US", {json.dumps(options)});\nlet s="";for(let i=0;i<{n};i++)s=nf.{operation};print(s);\n')
   # Warm the source, shared runtime and lazy engine native-code caches.
   subprocess.run([a.offscript,'run',str(script)],stdout=subprocess.DEVNULL,check=True,timeout=180)
   samples=[]
   for repeat in range(3):
    r=subprocess.run(['taskset','-c','2','perf','stat','-x,','-e','instructions:u','--',a.offscript,'run',str(script)],capture_output=True,text=True,check=True,timeout=180)
    value=re.search(r'(?m)^(\d+),,instructions:u,',r.stderr)
    if not value: raise RuntimeError(r.stderr)
    samples.append(int(value[1]))
   counts[n]=samples
  med=lambda n:sorted(counts[n])[1]
  results[style]={'samples':counts,'first':med(1)-med(0),'thousandth':med(1000)-med(999),'steady_per_call':(med(10000)-med(1000))/9000}
 pathlib.Path(a.out).write_text(json.dumps(results,indent=2)+'\n')
print(json.dumps(results,indent=2))
