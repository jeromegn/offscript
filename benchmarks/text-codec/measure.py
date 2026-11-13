#!/usr/bin/env python3
"""Warm N-minus-zero instruction counts. Run under an 8 GiB systemd scope."""
import argparse, json, os, pathlib, re, subprocess, time
p=argparse.ArgumentParser();p.add_argument('--ferro',default='target/test262/ferroscript');p.add_argument('--out',default='target/text-codec/bench');p.add_argument('--operations',nargs='+',default=['encode','encodeInto','decode']);p.add_argument('--repeats',type=int,default=2);p.add_argument('--cpu',default='16');a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/'cache'))
rows=[]
def execute(command,path,tag,environment):
    stat=root/(tag+'.perf');start=time.monotonic()
    r=subprocess.run(['taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','-o',str(stat),*command,str(path)],env=environment,text=True,capture_output=True,timeout=180)
    if r.returncode: raise RuntimeError(str(command)+r.stdout+r.stderr)
    count=int(next(l.split(',')[0] for l in stat.read_text().splitlines() if ',instructions:u,' in l))
    elapsed=float(re.search(r'elapsed (\d+)',r.stdout)[1]);return count,elapsed,time.monotonic()-start
for size,iterations in [(16,200000),(1024,32768),(1048576,64)]:
 for kind in ['ascii','mixed']:
  text="'a'.repeat(%d)"%size if kind=='ascii' else "'Aé中😀'.repeat(%d)+'x'.repeat(%d)"%(size//5,size%5)
  for op in a.operations:
   body={'encode':'result = encoder.encode(text); checksum += result.length;', 'encodeInto':'result = encoder.encodeInto(text, destination); checksum += result.written;', 'decode':'result = decoder.decode(bytes); checksum += result.length;'}[op]
   paths=[]
   for n in [0,iterations]:
    path=root/f'{op}-{kind}-{size}-{n}.js'
    path.write_text(f"const text={text}; const encoder=new TextEncoder(); const decoder=typeof TextDecoder==='function'?new TextDecoder():null; const bytes=encoder.encode(text); const destination=new Uint8Array(bytes.length);\nfunction bench(n){{let checksum=0;let result;const start=Date.now();for(let i=0;i<n;i++){{{body}}} console.log('elapsed '+(Date.now()-start)+' checksum '+checksum);}} bench({n});\n")
    paths.append(path)
   for mode in ['native','interpreter','node']:
    e=dict(env);cmd=[node] if mode=='node' else [str(pathlib.Path(a.ferro).resolve()),'run']
    if mode=='interpreter':e['FERROSCRIPT_TIER_THRESHOLD']='inf';cmd+=['--tiered']
    # Fill code caches before counting. Keep the zero and nonzero source exact.
    for path in paths:
     r=subprocess.run([*cmd,str(path)],env=e,text=True,capture_output=True,timeout=180)
     if r.returncode:raise RuntimeError(r.stdout+r.stderr)
    samples=[]
    for rep in range(a.repeats):
     values=[execute(cmd,path,f'{op}-{kind}-{size}-{mode}-{n}-{rep}',e) for n,path in enumerate(paths)]
     samples.append({'instructions_per_unit':(values[1][0]-values[0][0])/(iterations*size),'ns_per_unit':values[1][1]*1e6/(iterations*size),'counts':[v[0] for v in values]})
    row=dict(operation=op,kind=kind,units=size,iterations=iterations,mode=mode,samples=samples,load=pathlib.Path('/proc/loadavg').read_text().strip());rows.append(row)
    print(json.dumps(row),flush=True);(root/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
