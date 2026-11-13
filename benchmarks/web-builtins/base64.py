#!/usr/bin/env python3
"""N-minus-zero base64 input-character instruction counts, native vs pinned Node."""
import argparse,json,os,pathlib,subprocess,statistics
p=argparse.ArgumentParser();p.add_argument('--out',required=True);p.add_argument('--cpu',default='16');p.add_argument('--repeats',type=int,default=3);a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/'cache'))
rows=[]
for size,iterations in [(16,200000),(1024,32768),(1048576,32)]:
 for operation in ['btoa','atob']:
  text=f"'a'.repeat({size})" if operation=='btoa' else f"'YWFh'.repeat({size//4})"
  paths=[]
  for n in [0,iterations]:
   path=root/f'{operation}-{size}-{n}.js'
   path.write_text(f"const text={text}; function bench(n){{let total=0;for(let i=0;i<n;i++){{total+={operation}(text).length;}} console.log(total);}} bench({n});\n")
   paths.append(path)
  for mode in ['native','node']:
   command=[node] if mode=='node' else [str(pathlib.Path('target/test262/ferroscript').resolve()),'run']
   for path in paths:subprocess.run([*command,str(path)],env=env,capture_output=True,check=True,timeout=180)
   samples=[]
   for rep in range(a.repeats):
    counts=[]
    for index,path in enumerate(paths):
     stat=root/f'{operation}-{size}-{mode}-{rep}-{index}.perf'
     r=subprocess.run(['taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','-o',str(stat),*command,str(path)],env=env,capture_output=True,text=True,timeout=180,check=True)
     counts.append(int(next(l.split(',')[0] for l in stat.read_text().splitlines() if ',instructions:u,' in l)))
    samples.append({'counts':counts,'instructions_per_input_character':(counts[1]-counts[0])/(iterations*size)})
   row={'mode':mode,'operation':operation,'size':size,'iterations':iterations,'samples':samples,'median':statistics.median(s['instructions_per_input_character'] for s in samples),'load':pathlib.Path('/proc/loadavg').read_text().strip()};rows.append(row)
   print(json.dumps(row),flush=True);(root/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
