#!/usr/bin/env python3
"""N-minus-zero structuredClone instructions per element/byte/node; pinned Node."""
import argparse,json,os,pathlib,subprocess,statistics
p=argparse.ArgumentParser();p.add_argument('--out',required=True);p.add_argument('--cpu',default='16');p.add_argument('--repeats',type=int,default=3);a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/'cache'));rows=[]
workloads=[
 ('number-array',1000,2048,"const input=Array.from({length:1000},(_,i)=>i+0.5);","output.length+output[999]"),
 ('array-buffer',102400,8192,"const input=new ArrayBuffer(102400);new Uint8Array(input)[102399]=7;","output.byteLength+new Uint8Array(output)[102399]"),
 ('object-graph',10000,16,"function make(i){if(i>=10000)return null;return {i,left:make(i*2+1),right:make(i*2+2)};}const input=make(0);","output.left.i+output.right.i")]
for operation,size,iterations,setup,checksum in workloads:
 paths=[]
 for n in [0,iterations]:
  path=root/f'{operation}-{n}.js';path.write_text(f'{setup} function bench(n){{let total=0;for(let i=0;i<n;i++){{const output=structuredClone(input);total+={checksum};}}console.log(total);}}bench({n});\n');paths.append(path)
 for mode in ['native','node']:
  command=[node] if mode=='node' else [str(pathlib.Path('target/test262/ferroscript').resolve()),'run']
  expected=['0\n',str(int(iterations*({'number-array':1999.5,'array-buffer':102407,'object-graph':3}[operation])))+'\n']
  for i,path in enumerate(paths):
   run=subprocess.run([*command,str(path)],env=env,capture_output=True,text=True,check=True,timeout=180)
   if run.stdout!=expected[i]:raise RuntimeError((operation,mode,run.stdout,expected[i]))
  samples=[]
  for rep in range(a.repeats):
   counts=[]
   for index,path in enumerate(paths):
    stat=root/f'{operation}-{mode}-{rep}-{index}.perf'
    r=subprocess.run(['taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','-o',str(stat),*command,str(path)],env=env,capture_output=True,text=True,timeout=180,check=True)
    if r.stdout!=expected[index]:raise RuntimeError(r.stdout)
    counts.append(int(next(l.split(',')[0] for l in stat.read_text().splitlines() if ',instructions:u,' in l)))
   samples.append({'counts':counts,'instructions_per_unit':(counts[1]-counts[0])/(iterations*size)})
  row={'mode':mode,'operation':operation,'units':size,'unit':'byte' if operation=='array-buffer' else 'element' if operation=='number-array' else 'node','iterations':iterations,'samples':samples,'median':statistics.median(s['instructions_per_unit'] for s in samples),'load':pathlib.Path('/proc/loadavg').read_text().strip()};rows.append(row);print(json.dumps(row),flush=True)
  (root/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
