#!/usr/bin/env python3
"""Run fetched wasm/jsapi inputs with the repository's original browser-free shim.

No suite source is copied outside target/. Counts distinguish assertion failures,
setup/engine failures, pending cases and unavailable browser harness resources.
"""
import argparse, ast, collections, concurrent.futures, json, os
from pathlib import Path
import re, subprocess
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--checkout',default='target/web-assembly-wpt')
p.add_argument('--binary',default='target/test262/ferroscript')
p.add_argument('--out',default='target/web-assembly-perf/wpt')
p.add_argument('--jobs',type=int,default=2)
p.add_argument('--node',action='store_true')
a=p.parse_args();checkout=Path(a.checkout).resolve();root=checkout/'wasm/jsapi';out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
# Share our existing shim without importing its command-line runner.
shim=next(ast.literal_eval(n.value) for n in ast.parse(Path('benchmarks/web-fetch/wpt.py').read_text()).body if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=='shim' for t in n.targets))
files=sorted([*root.rglob('*.any.js'),*(f for f in root.rglob('*.html') if 'resources' not in f.relative_to(root).parts)])
def run(item):
 index,file=item;relative=file.relative_to(root);group=relative.parts[0] if len(relative.parts)>1 else '.'
 row={'file':str(relative),'directory':group,'passed':0,'failed':0,'pending':0}
 if file.suffix=='.html':row['unsupported_harness']='HTML frames and realms';return row
 source=file.read_text();resources=[]
 try:
  for name in re.findall(r'^// META: script=(.*)$',source,re.M):
   dependency=checkout/name.lstrip('/') if name.startswith('/') else file.parent/name
   resources.append(dependency.read_text())
 except FileNotFoundError as e:
  row.update(unsupported_harness=str(e.filename));return row
 # ESM integration needs a browser module loader and a served WPT URL space.
 if group=='esm-integration':row['unsupported_harness']='served ESM fixtures';return row
 script=out/f'{index:03}.js';script.write_text(shim+'\n'+'\n'.join(resources)+'\n'+source+'\n__wptRegistrationDone=true;__wptFinish();console.log("HARNESS_REGISTERED");\n')
 binary=str(Path(a.binary).resolve());cmd=[binary,str(script)] if a.node else [binary,'run',str(script)]
 env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(out/'cache'),RAYON_NUM_THREADS='2')
 try:
  r=subprocess.run(['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','90','taskset','-c','6,7,8,9',*cmd],env=env,capture_output=True,text=True,timeout=100)
  output=r.stdout+r.stderr;row['exit']=r.returncode
 except subprocess.TimeoutExpired as e:
  output=(e.stdout or b'')+(e.stderr or b'');output=output.decode(errors='replace');row['timeout']=True
 (out/f'{index:03}.log').write_text(output)
 row.update(passed=len(re.findall(r'^PASS ',output,re.M)),failed=len(re.findall(r'^FAIL ',output,re.M)))
 row['registered']=len(re.findall(r'^REGISTER ',output,re.M));row['pending']=row['registered']-row['passed']-row['failed']
 row['setup_or_engine_failure']='HARNESS_REGISTERED' not in output
 return row
rows=[]
with concurrent.futures.ThreadPoolExecutor(max_workers=a.jobs) as pool:
 for row in pool.map(run,enumerate(files)):
  rows.append(row);print(json.dumps(row),flush=True)
(out/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
summary={}
for row in rows:
 group=summary.setdefault(row['directory'],collections.Counter());group['files']+=1
 for k in ['passed','failed','pending','unsupported_harness','setup_or_engine_failure','timeout']:
  group[k]+=int(bool(row.get(k))) if k in ['unsupported_harness','setup_or_engine_failure','timeout'] else row[k]
(out/'summary.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps(summary,indent=2))
