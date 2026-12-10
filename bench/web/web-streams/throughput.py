#!/usr/bin/env python3
"""Warm, pinned, N-minus-zero Streams workloads; instructions are primary."""
import argparse,pathlib,subprocess,json,statistics,os,re,time
p=argparse.ArgumentParser();p.add_argument('--out',default='target/web-streams/throughput');p.add_argument('--chunks',type=int,default=100000);p.add_argument('--repeats',type=int,default=3);p.add_argument('--cpu',default='16');a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
engines={'offscript':str(pathlib.Path('target/test262/offscript').resolve()),'node':'/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'}
rows=[]
for kind,size,n in [(k,s,a.chunks) for k in ['reader','identity'] for s in [1,1024,65536]]+[('pipeTo',65536,1600)]:
 scripts={}
 for count in [0,n]:
  f=root/f'{kind}-{size}-{count}.js'
  body='''async function workload(count) {
  const chunk = new Uint8Array(SIZE); let remaining = count, total = 0;
  const source = new ReadableStream({pull(c) { if(remaining>0) {remaining--; c.enqueue(chunk);} else c.close(); }}, {highWaterMark:0});
'''.replace('SIZE',str(size))
  if kind=='pipeTo':body+='''  const sink = new WritableStream({write(x) { total += x.byteLength; }});
  const start = Date.now(); await source.pipeTo(sink);
'''
  else:
   body+='  const output = '+('source.pipeThrough(new TransformStream())' if kind=='identity' else 'source')+''';
  const reader = output.getReader(); const start = Date.now();
  while (true) { const result = await reader.read(); if(result.done) break; total += result.value.byteLength; }
'''
  body+='  return [total,Date.now()-start];\n}\n(async function(){await workload(10000);await new Promise(resolve=>setTimeout(resolve,50));const r=await workload('+str(count)+');console.log("BENCH",r[0],r[1]);})().catch(e=>{console.log("FAIL",e.name,e.message);throw e;});\n'
  f.write_text(body);scripts[count]=f
 for engine,binary in engines.items():
  for count in [0,n]:
   cmd=[binary,'run',str(scripts[count])] if engine=='offscript' else [binary,str(scripts[count])]
   r=subprocess.run(['taskset','-c',a.cpu]+cmd,capture_output=True,text=True,timeout=300)
   if r.returncode:raise RuntimeError(r.stdout+r.stderr)
 for rep in range(a.repeats):
  for engine,binary in engines.items():
   samples={}
   for count in [0,n]:
    perf=root/f'{kind}-{size}-{engine}-{rep}-{count}.perf'
    cmd=[binary,'run',str(scripts[count])] if engine=='offscript' else [binary,str(scripts[count])]
    load=pathlib.Path('/proc/loadavg').read_text().strip();start=time.monotonic()
    r=subprocess.run(['taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','-o',str(perf)]+cmd,capture_output=True,text=True,timeout=180)
    elapsed=time.monotonic()-start
    (perf.with_suffix('.log')).write_text(r.stdout+r.stderr)
    m=re.search(r'BENCH (\d+) (\d+)',r.stdout)
    if r.returncode or not m or int(m[1])!=count*size:raise RuntimeError(r.stdout+r.stderr)
    instr=int(next(line for line in perf.read_text().splitlines() if line and not line.startswith('#')).split(',')[0]);samples[count]={'instructions':instr,'ms':int(m[2]),'wall_seconds':elapsed,'load':load}
   row={'kind':kind,'size':size,'chunks':n,'engine':engine,'repeat':rep,'samples':samples,'instructions_per_chunk':(samples[n]['instructions']-samples[0]['instructions'])/n,'chunks_per_second':n*1000/max(1,samples[n]['ms']-samples[0]['ms'])}
   rows.append(row);print(json.dumps(row),flush=True);(root/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
