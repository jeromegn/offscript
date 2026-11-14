#!/usr/bin/env python3
"""Run downloaded Streams WPT files through our original non-browser shim."""
import argparse,json,pathlib,re,subprocess,os
p=argparse.ArgumentParser();p.add_argument('paths',nargs='+');p.add_argument('--engine',default='target/test262/ferroscript');p.add_argument('--timeout',type=int,default=120);p.add_argument('--out',default='target/web-streams/wpt-results');a=p.parse_args()
root=pathlib.Path('target/web-streams/wpt').resolve();out=pathlib.Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
shim=pathlib.Path('benchmarks/web-streams/wpt-shim.js').read_text(); results=[]
paths=[]
for path in a.paths:
 x=root/path
 paths.extend(sorted(x.glob('*.any.js')) if x.is_dir() else [x])
for path in paths:
 seen=set();sources=[]
 def include(file):
  file=file.resolve()
  if file in seen:return
  seen.add(file)
  if file == root/'common/sab.js':
   # The public helper discovers SAB through WebAssembly.Memory. The engine
   # already supplies SAB directly; this original adapter needs no Wasm JS API.
   sources.append('function createBuffer(type, length, options) { if (type === "SharedArrayBuffer") return new SharedArrayBuffer(length, options); if (type === "ArrayBuffer") return new ArrayBuffer(length, options); throw new TypeError("Unknown buffer kind"); }')
   return
  text=file.read_text()
  for rel in re.findall(r'^// META: script=(.*)$',text,re.M):
   dependency = root/rel.lstrip('/') if rel.startswith('/') else file.parent/rel
   if not dependency.exists(): raise RuntimeError('unavailable harness resource '+rel)
   include(dependency)
  sources.append(text)
 try:
  include(path)
  bundle=out/(str(path.relative_to(root)).replace('/','-'))
  bundle.write_text("'use strict';\n"+shim+'\n'+ '\n'.join(sources)+'\n__wptRun();\n')
  command=[str(pathlib.Path(a.engine).resolve()),'run',str(bundle)] if 'ferroscript' in a.engine else [a.engine,str(bundle)]
  r=subprocess.run(command,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=a.timeout)
  (bundle.with_suffix('.log')).write_text(r.stdout)
  count=re.search(r'RESULT (\d+) (\d+) (\d+)',r.stdout)
  passed=len(re.findall(r'^PASS ',r.stdout,re.M));failed=len(re.findall(r'^FAIL ',r.stdout,re.M))
  row={'path':str(path.relative_to(root)),'passed':passed,'failed':failed,'complete':bool(count),'exit':r.returncode}
 except Exception as e:row={'path':str(path.relative_to(root)),'error':str(e)}
 results.append(row);print(json.dumps(row),flush=True)
 (out/'results.json').write_text(json.dumps(results,indent=2)+'\n')
