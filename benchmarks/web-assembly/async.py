#!/usr/bin/env python3
"""Measure asynchronous API return, timer latency and completion for original Wasm.

No builds/downloads. Run in a quiet window; pin to one core and record load.
The default Node comparison uses its default compiler settings, not an eager
optimizing-only configuration. Each process starts with an empty module cache.
"""
import argparse,hashlib,importlib.util,json,os,re,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary',required=True)
p.add_argument('--node',default='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node')
p.add_argument('--out',required=True)
p.add_argument('--cpu',default='3')
p.add_argument('--runs',type=int,default=5)
p.add_argument('--max-load',type=float,default=5)
a=p.parse_args();out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
spec=importlib.util.spec_from_file_location('bench',Path('scripts/bench-web-assembly.py'));b=importlib.util.module_from_spec(spec);spec.loader.exec_module(b)
script=out/'compile.js';script.write_text(b.ENCODER+b.COMPILE+'''
var bytes=synthetic(4096,82,false),WA=WebAssembly;
new WA.Module(new Uint8Array(magic));
var compile=WA.compile,clock=performance,schedule=setTimeout,timer=-1;
// Keep namespace lookup and first timer-service initialization outside the API
// interval; first background worker creation remains part of compile().
schedule(function(){},0);clock.now();var begin=clock.now();
schedule(function(){timer=clock.now()-begin},0);
var apiStart=clock.now(),promise=compile(bytes),returned=clock.now()-apiStart;
promise.then(function(){console.log('ASYNC',bytes.length,returned,clock.now()-begin,timer)});
''')
binaries={'candidate':str(Path(a.binary).resolve()),'node':str(Path(a.node).resolve())}
record={'cpu':a.cpu,'max_load':a.max_load,'binaries':{k:{'path':v,'sha256':hashlib.file_digest(open(v,'rb'),'sha256').hexdigest()} for k,v in binaries.items()},'rows':[]}
for i in range(-1,a.runs):
 for kind in (['candidate','node'] if i%2==0 else ['node','candidate']):
  while i>=0 and os.getloadavg()[0]>a.max_load:time.sleep(5)
  env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(out/'cache'))
  for k in ['FERROSCRIPT_TIER_THRESHOLD','FERROSCRIPT_LAZY','FERROSCRIPT_WASM_TRACE','FERROSCRIPT_PERF_MAP']:env.pop(k,None)
  cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','180','taskset','-c',a.cpu,binaries[kind]]+(['run'] if kind=='candidate' else [])+[str(script)]
  load=list(os.getloadavg());r=subprocess.run(cmd,env=env,capture_output=True,text=True,timeout=200)
  (out/f'{kind}-{i}.log').write_text(r.stdout+r.stderr)
  if r.returncode:raise RuntimeError(r.stderr)
  match=re.search(r'ASYNC (\d+) (\S+) (\S+) (\S+)',r.stdout)
  if not match:raise RuntimeError(r.stdout)
  row={'kind':kind,'repeat':i,'bytes':int(match[1]),'api_return_ms':float(match[2]),'complete_ms':float(match[3]),'timer_ms':float(match[4]),'load_before':load,'load_after':list(os.getloadavg())}
  if i>=0:record['rows'].append(row);print(json.dumps(row),flush=True)
  (out/'results.json').write_text(json.dumps(record,indent=2)+'\n')
