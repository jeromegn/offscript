#!/usr/bin/env python3
"""Equivalent N-minus-zero URL workloads; instructions are primary."""
import argparse,json,pathlib,subprocess,statistics,os
p=argparse.ArgumentParser();p.add_argument('--only',nargs='*');p.add_argument('--out',default='target/web-url/operations');p.add_argument('--repeats',type=int,default=3);p.add_argument('--cpu',default='16');a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
workloads={
 'pattern-test':("const p=new URLPattern({pathname:'/products/:id'});const input='https://example.com/products/42';",'p.test(input)',200000),
 'absolute':("const input='https://example.com/products/item?x=1#top';",'new URL(input).href.length',200000),
 'relative':("const input='../item?x=1';const base='https://example.com/products/list';",'new URL(input,base).href.length',200000),
 'long-query':("const input='https://example.com/?'+('x=123456789&'.repeat(1024));",'new URL(input).href.length',10000),
 'get':("const p=new URLSearchParams('a=1&b=2&c=3&d=4&x=last');", "p.get('x').length",1000000),
}
rows=[];env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/'cache'))
for operation,(setup,expression,n) in workloads.items():
 if a.only and operation not in a.only:continue
 for mode,command in [('native',[str(pathlib.Path('target/test262/ferroscript').resolve()),'run']),('node',[node])]:
  paths=[]
  for count in [0,n]:
   f=root/f'{operation}-{mode}-{count}.js';f.write_text(setup+f'function bench(n){{let total=0;for(let i=0;i<n;i++)total+={expression};console.log(total);}}bench({count});\n');paths.append(f)
   r=subprocess.run(command+[str(f)],env=env,capture_output=True,text=True,timeout=300,check=True)
   if r.stderr:raise RuntimeError(r.stderr)
  samples=[]
  for rep in range(a.repeats):
   counts=[]
   for i,f in enumerate(paths):
    stat=root/f'{operation}-{mode}-{rep}-{i}.perf'
    r=subprocess.run(['taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','-o',str(stat),*command,str(f)],env=env,capture_output=True,text=True,timeout=300,check=True)
    if r.stderr:raise RuntimeError(r.stderr)
    counts.append(int(next(l.split(',')[0] for l in stat.read_text().splitlines() if ',instructions:u,' in l)))
   samples.append({'counts':counts,'instructions_per_operation':(counts[1]-counts[0])/n})
  row={'operation':operation,'mode':mode,'n':n,'median':statistics.median(x['instructions_per_operation'] for x in samples),'samples':samples,'load':pathlib.Path('/proc/loadavg').read_text().strip()};rows.append(row);print(json.dumps(row),flush=True);(root/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
