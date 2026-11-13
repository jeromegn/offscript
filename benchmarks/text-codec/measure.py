#!/usr/bin/env python3
"""Warm N-minus-zero instruction counts. Run under an 8 GiB systemd scope."""
import argparse, json, os, pathlib, re, subprocess, time
p=argparse.ArgumentParser();p.add_argument('--ferro',default='target/test262/ferroscript');p.add_argument('--out',default='target/text-codec/bench');p.add_argument('--operations',nargs='+',default=['encode','encodeInto','decode']);p.add_argument('--repeats',type=int,default=2);p.add_argument('--cpu',default='16');p.add_argument('--sizes',nargs='+',type=int,default=[16,1024,1048576]);p.add_argument('--kinds',nargs='+',default=['ascii','mixed']);p.add_argument('--modes',nargs='+',default=['native','interpreter','node']);p.add_argument('--storage',choices=['ordinary','gc','linear'],default='ordinary');p.add_argument('--iterations',type=int);p.add_argument('--bulk-off',action='store_true');a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/'cache'))
if a.bulk_off:env['FERROSCRIPT_CODEC_BULK']='0'
rows=[]
def execute(command,path,tag,environment):
    stat=root/(tag+'.perf');start=time.monotonic()
    r=subprocess.run(['taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','-o',str(stat),*command,str(path)],env=environment,text=True,capture_output=True,timeout=180)
    if r.returncode: raise RuntimeError(str(command)+r.stdout+r.stderr)
    count=int(next(l.split(',')[0] for l in stat.read_text().splitlines() if ',instructions:u,' in l))
    elapsed=float(re.search(r'elapsed (\d+)',r.stdout)[1]);return count,elapsed,time.monotonic()-start
for size in a.sizes:
 iterations=a.iterations or {0:200000,16:200000,1024:32768,1048576:64}[size]
 for kind in a.kinds:
  text="'a'.repeat(%d)"%size if kind=='ascii' else "'Aé中😀'.repeat(%d)+'x'.repeat(%d)"%(size//5,size%5)
  if kind=='runs':text="('a'.repeat(63)+'é中😀').repeat(%d).slice(0,%d)"%((size+66)//67,size)
  storage=""
  if a.storage=='gc':storage="let snapshot=new Uint8Array(new ArrayBuffer(bytes.length,{maxByteLength:bytes.length})); snapshot.set(bytes);bytes=snapshot;"
  if a.storage=='linear':storage="let snapshot=new Uint8Array(new ArrayBuffer(Math.max(262144,bytes.length)+1),1,bytes.length);snapshot.set(bytes);bytes=snapshot;"
  for op in a.operations:
   body={'encode':'result = encoder.encode(text); checksum += result.length;', 'encodeInto':'result = encoder.encodeInto(text, destination); checksum += result.written;', 'decode':'result = decoder.decode(bytes); checksum += result.length;', 'control':'checksum += 1;'}[op]
   declaration='const' if a.storage=='ordinary' else 'let'
   paths=[]
   for n in [0,iterations]:
    path=root/f'{op}-{kind}-{size}-{n}.js'
    path.write_text(f"const text={text}; const encoder=new TextEncoder(); const decoder=typeof TextDecoder==='function'?new TextDecoder():null; {declaration} bytes=encoder.encode(text); {storage} const destination=new Uint8Array(bytes.length);\nfunction bench(n){{let checksum=0;let result;const start=Date.now();for(let i=0;i<n;i++){{{body}}} console.log('elapsed '+(Date.now()-start)+' checksum '+checksum);}} bench({n});\n")
    paths.append(path)
   for mode in a.modes:
    e=dict(env);cmd=[node] if mode=='node' else [str(pathlib.Path(a.ferro).resolve()),'run']
    if mode=='interpreter':e['FERROSCRIPT_TIER_THRESHOLD']='inf';cmd+=['--tiered']
    # Fill code caches before counting. Keep the zero and nonzero source exact.
    for path in paths:
     r=subprocess.run([*cmd,str(path)],env=e,text=True,capture_output=True,timeout=180)
     if r.returncode:raise RuntimeError(r.stdout+r.stderr)
    samples=[]
    for rep in range(a.repeats):
     values=[execute(cmd,path,f'{op}-{kind}-{size}-{mode}-{n}-{rep}',e) for n,path in enumerate(paths)]
     samples.append({'instructions_per_unit':(values[1][0]-values[0][0])/(iterations*max(1,size)),'ns_per_unit':values[1][1]*1e6/(iterations*max(1,size)),'counts':[v[0] for v in values]})
    row=dict(operation=op,kind=kind,units=size,iterations=iterations,mode=mode,storage=a.storage,samples=samples,load=pathlib.Path('/proc/loadavg').read_text().strip());rows.append(row)
    print(json.dumps(row),flush=True);(root/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
