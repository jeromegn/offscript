#!/usr/bin/env python3
"""Equivalent timer/message round trips: warm caches, N-minus-zero instructions.
Timer chains enqueue their next timer from a microtask so HTML nesting clamping
is not the benchmark's dominant cost. Node still imposes its own minimum delay.
"""
import argparse,json,os,pathlib,re,statistics,subprocess
p=argparse.ArgumentParser();p.add_argument('--kind',choices=['timers','timer-burst','messaging','messaging-pingpong'],required=True);p.add_argument('--count',type=int,default=1024);p.add_argument('--payload-bytes',type=int,default=0);p.add_argument('--repeats',type=int,default=3);p.add_argument('--binary',default='target/test262/offscript');p.add_argument('--out',required=True);p.add_argument('--cpu',default='16');a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
for n in [0,a.count]:
 common=f'const N={n};let i=0;const started=Date.now();function finish(){{console.log("RESULT",N,Date.now()-started)}}\n'
 if a.kind=='timers':
  body='function next(){setTimeout(function(){if(++i<N)queueMicrotask(next);else finish()},0)}if(N)next();else finish();'
 elif a.kind=='timer-burst':
  body='function received(){if(++i===N)finish()}for(let j=0;j<N;j++)setTimeout(received,0);if(!N)finish();'
 else:
  if a.kind=='messaging-pingpong':
   body='const c=new MessageChannel();c.port2.onmessage=function(e){c.port2.postMessage(e.data)};c.port1.onmessage=function(e){if(e.data.x!==i)throw Error("payload");if(++i<N)c.port1.postMessage({x:i});else{c.port1.close();c.port2.close();finish()}};if(N)c.port1.postMessage({x:0});else{c.port1.close();c.port2.close();finish()}'
  else:
   body='const c=new MessageChannel();c.port1.onmessage=function(e){if(e.data.x!==i)throw Error("payload");if(++i<N)c.port2.postMessage({x:i});else{c.port1.close();c.port2.close();finish()}};if(N)c.port2.postMessage({x:0});else{c.port1.close();c.port2.close();finish()}'
  if a.payload_bytes:
   body=f'const payload=new Uint8Array({a.payload_bytes});payload[0]=17;payload[payload.length-1]=19;'+body.replace('if(e.data.x!==i)','if(e.data.bytes.length!==payload.length||e.data.bytes[0]!==17||e.data.bytes[payload.length-1]!==19||e.data.x!==i)').replace('{x:i}','{x:i,bytes:payload}').replace('{x:0}','{x:0,bytes:payload}')
 (root/f'{n}.js').write_text(common+body+'\n')
results=[]
for engine,binary in [('offscript',str(pathlib.Path(a.binary).resolve())),('node',node)]:
 env=dict(os.environ,OFFSCRIPT_CACHE_DIR=str(root/'cache'))
 command=lambda n:[binary,'run',str(root/f'{n}.js')] if engine=='offscript' else [binary,str(root/f'{n}.js')]
 for n in [0,a.count]:
  r=subprocess.run(command(n),env=env,text=True,capture_output=True,timeout=120)
  if r.returncode:raise RuntimeError(r.stdout+r.stderr)
 for rep in range(a.repeats):
  sample={}
  for n in [0,a.count]:
   stat=root/f'{engine}-{rep}-{n}.perf'
   r=subprocess.run(['taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','-o',str(stat),*command(n)],env=env,text=True,capture_output=True,timeout=120)
   if r.returncode:raise RuntimeError(r.stdout+r.stderr)
   ins=int(next(x.split(',')[0] for x in stat.read_text().splitlines() if ',instructions:u,' in x))
   ms=int(re.search(r'RESULT \d+ (\d+)',r.stdout)[1]);sample[str(n)]={'instructions':ins,'loop_ms':ms}
  row={'engine':engine,'repeat':rep,'samples':sample,'instructions_per_roundtrip':(sample[str(a.count)]['instructions']-sample['0']['instructions'])/a.count,'ms_per_roundtrip':sample[str(a.count)]['loop_ms']/a.count,'load':pathlib.Path('/proc/loadavg').read_text().strip()}
  results.append(row);print(json.dumps(row),flush=True)
 out={'kind':a.kind,'deliveries_per_roundtrip':2 if a.kind=='messaging-pingpong' else 1,'payload_bytes':a.payload_bytes,'count':a.count,'cpu':a.cpu,'samples':results,'medians':{name:{k:statistics.median(r[k] for r in results if r['engine']==name) for k in ['instructions_per_roundtrip','ms_per_roundtrip']} for name in ['offscript','node'] if any(r['engine']==name for r in results)}}
 (root/'results.json').write_text(json.dumps(out,indent=2)+'\n')
print(json.dumps(out['medians'],indent=2))
