#!/usr/bin/env python3
"""Original API work and control measurements, with instructions primary."""
import argparse,json,pathlib,re,subprocess,statistics,os
p=argparse.ArgumentParser();p.add_argument('name');p.add_argument('--n',type=int,default=10000);p.add_argument('--cpu',default='16');a=p.parse_args()
root=pathlib.Path('target/web-fetch/bench')/a.name;root.mkdir(parents=True,exist_ok=True)
source=pathlib.Path('benchmarks/web-fetch/'+a.name+'.js').read_text();rows=[]
engines={'ferro':['target/test262/ferroscript','run'],'node':['/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node']}
for name,command in engines.items():
 for n in [0,a.n]:
  script=root/f'{name}-{n}.js';script.write_text(re.sub(r'const count = .*?;',f'const count = {n};',source,count=1));env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root.resolve()/'cache'))
  subprocess.run(command+[str(script)],env=env,check=True,capture_output=True,timeout=300)
  for rep in range(3):
   report=root/f'{name}-{n}-{rep}.perf';r=subprocess.run(['taskset','-c',a.cpu,'perf','stat','--no-big-num','-e','instructions:u','-o',str(report),*command,str(script)],env=env,capture_output=True,text=True,timeout=300,check=True)
   value=int(re.search(r'^\s*(\d+)\s+instructions:u',report.read_text(),re.M)[1]);row=dict(engine=name,n=n,rep=rep,instructions=value,stdout=r.stdout.strip(),load=pathlib.Path('/proc/loadavg').read_text().strip());rows.append(row);print(json.dumps(row),flush=True)
result={name:(statistics.median(r['instructions'] for r in rows if r['engine']==name and r['n']==a.n)-statistics.median(r['instructions'] for r in rows if r['engine']==name and r['n']==0))/a.n for name in engines}
(root/'results.json').write_text(json.dumps(dict(visits=rows,instructions_per_operation=result),indent=2)+'\n');print(json.dumps(result))
