#!/usr/bin/env python3
"""Run fetched wasm/jsapi inputs with the repository's original browser-free shim.

No suite source is copied outside target/. Counts distinguish assertion failures,
setup/engine failures, pending cases and unavailable browser harness resources.
"""
import argparse, ast, base64, collections, concurrent.futures, json, os
from pathlib import Path
import re, subprocess, fnmatch
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--checkout',default='target/web-assembly-wpt')
p.add_argument('--binary',default='target/test262/ferroscript')
p.add_argument('--out',default='target/web-assembly-perf/wpt')
p.add_argument('--jobs',type=int,default=2)
p.add_argument('--node',action='store_true')
p.add_argument('--node-features',action='store_true',help='Enable Node 24 type-reflection and JSPI flags for the oracle run')
p.add_argument('--include-esm',action='store_true',help='Execute import tests against the real module loader; do not substitute instantiate()')
p.add_argument('--realm-binary',help='Headless same-store realm example for the constructor-realm HTML test')
p.add_argument('--match',default='*',help='Only matching relative paths (the full run is the default)')
a=p.parse_args();checkout=Path(a.checkout).resolve();root=checkout/'wasm/jsapi';out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
# Share our existing shim without importing its command-line runner.
shim=next(ast.literal_eval(n.value) for n in ast.parse(Path('benchmarks/web-fetch/wpt.py').read_text()).body if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=='shim' for t in n.targets))
shim=shim.replace("console.log('FAIL',id,name,String(e));","console.log('FAIL',id,name,String(e));if(e&&e.stack)console.log('FAIL_STACK',e.stack);")
shim+='\nfunction assert_in_array(value,array,message){assert_true(array.includes(value),message)}\nfunction assert_implements(value,message){assert_true(!!value,message)}\n'
files=sorted([*root.rglob('*.any.js'),*(f for f in root.rglob('*.html') if 'resources' not in f.relative_to(root).parts)])
files=[f for f in files if fnmatch.fnmatch(str(f.relative_to(root)),a.match)]
def run(item):
 index,file=item;relative=file.relative_to(root);group=relative.parts[0] if len(relative.parts)>1 else '.'
 row={'file':str(relative),'directory':group,'passed':0,'failed':0,'pending':0}
 html=file.suffix=='.html'
 realm=html and relative.name=='proto-from-ctor-realm.html' and a.realm_binary is not None
 if html and not realm:row['unsupported_harness']='HTML browsing-context entry/incumbent settings and window.open' if relative.parts[0]=='functions' else 'same-store realm host not selected';return row
 source=file.read_text();resources=[]
 if realm:
  if a.node:resources.append('const __wptCreateRealm=()=>require("node:vm").runInNewContext("globalThis");')
  dependencies=re.findall(r'<script[^>]+src=[\"\']([^\"\']+)',source)
  dependencies=[n for n in dependencies if 'testharness' not in n]
  source='\n'.join(re.findall(r'<script\s*>([\s\S]*?)</script>',source))
  resources.append('const __wptRealms=Object.create(null);const document={querySelector(id){return {contentWindow:__wptRealms[id]||(__wptRealms[id]=__wptCreateRealm())}}};')
 else:dependencies=re.findall(r'^// META: script=(.*)$',source,re.M)
 try:
  for name in dependencies:
   dependency=checkout/name.lstrip('/') if name.startswith('/') else file.parent/name
   # WPT serves this legacy URL from its current WebIDL2 bundle.
   if name=='/resources/WebIDLParser.js':dependency=checkout/'resources/webidl2/lib/webidl2.js'
   resources.append(('var module=undefined,exports=undefined;\n' if a.node and name=='/resources/WebIDLParser.js' else '')+dependency.read_text())
 except FileNotFoundError as e:
  row.update(unsupported_harness=str(e.filename));return row
 if relative.name=='idlharness.any.js':
  routes={}
  for url in ['/interfaces/wasm-js-api.idl','/wasm/incrementer.wasm']:
   data=(checkout/url.lstrip('/')).read_bytes();routes[url]='data:application/octet-stream;base64,'+base64.b64encode(data).decode()
  resources.insert(0,'var GLOBAL={isWindow:()=>false,isWorker:()=>true,isShadowRealm:()=>false};const __wptNativeFetch=fetch;const __wptRoutes='+json.dumps(routes)+';globalThis.fetch=function(url){return __wptNativeFetch(__wptRoutes[url]||url)};')
 # The current JS module loader has no Wasm binary/source-phase module records.
 # Rewriting these imports to instantiate() would conceal the behavior tested.
 if group=='esm-integration' and not a.include_esm:row['unsupported_harness']='Wasm ESM/source-phase module records; use --include-esm to run the actual loader';return row
 if group=='esm-integration':
  # Move only the test driver's base URL to its original location. Imported
  # fixture modules keep their original bytes and relative dependency graph.
  pattern=r'(import(?:\.source)?\s*\(\s*)([\"\'])(\./[^\"\']+)([\"\'])'
  source=re.sub(pattern,lambda m:m[1]+m[2]+(file.parent/m[3]).resolve().as_uri()+m[4],source)
 # Imported fixture modules observe a browser testharness's global functions,
 # not the lexical scope of the ESM test driver. Publish our own shim only.
 harness=shim
 if group=='esm-integration':
  names=sorted(set(re.findall(r'(?:async\s+)?function\s+(\w+)\s*\(',shim)))
  harness+='\nObject.assign(globalThis,{'+','.join(names)+'});\n'
 diagnostic='\nconsole.log("HARNESS_REALM_ISOLATED", constructorRealm.WebAssembly.Module!==newTargetRealm.WebAssembly.Module && constructorRealm.WebAssembly.CompileError!==newTargetRealm.WebAssembly.CompileError);\n' if realm else ''
 script=out/(f'{index:03}.mjs' if group=='esm-integration' else f'{index:03}.js');script.write_text(('export {};\n' if group=='esm-integration' else '')+harness+'\n'+'\n'.join(resources)+'\n'+source+diagnostic+'\n__wptRegistrationDone=true;__wptFinish();console.log("HARNESS_REGISTERED");\n')
 binary=str(Path(a.realm_binary if realm else a.binary).resolve());cmd=[binary,str(script)] if a.node or realm else [binary,'run',str(script)]
 if a.node and group=='esm-integration':cmd.insert(1,'--experimental-wasm-modules')
 if a.node and a.node_features:cmd[1:1]=['--experimental-wasm-type-reflection','--experimental-wasm-jspi']
 if a.node and group!='esm-integration':cmd[1:1]=['-e',"globalThis.require=require;require('node:vm').runInThisContext(require('node:fs').readFileSync(process.argv[1],'utf8'),{filename:process.argv[1]})"]
 env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(out/'cache'),RAYON_NUM_THREADS='2')
 try:
  r=subprocess.run(['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','90','taskset','-c','6,7,8,9',*cmd],env=env,capture_output=True,text=True,timeout=100)
  output=r.stdout+r.stderr;row['exit']=r.returncode
 except subprocess.TimeoutExpired as e:
  output=(e.stdout or b'')+(e.stderr or b'');output=output.decode(errors='replace');row['timeout']=True
 (out/f'{index:03}.log').write_text(output)
 row.update(passed=len(re.findall(r'^PASS ',output,re.M)),failed=len(re.findall(r'^FAIL ',output,re.M)))
 if realm:row['realm_intrinsic_isolation']='HARNESS_REALM_ISOLATED true' in output
 row['registered']=len(re.findall(r'^REGISTER ',output,re.M));row['pending']=row['registered']-row['passed']-row['failed']
 row['setup_or_engine_failure']='HARNESS_REGISTERED' not in output
 if row['setup_or_engine_failure'] and (group in ['gc','js-string'] or group=='esm-integration' and 'import.source' in source):row['feature_dependent_setup']=group
 if group=='esm-integration':row['unimplemented_feature']='Wasm ESM/source-phase module records'
 return row
rows=[]
with concurrent.futures.ThreadPoolExecutor(max_workers=a.jobs) as pool:
 for row in pool.map(run,enumerate(files)):
  rows.append(row);print(json.dumps(row),flush=True)
(out/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
summary={}
for row in rows:
 group=summary.setdefault(row['directory'],collections.Counter());group['files']+=1
 for k in ['passed','failed','pending','unsupported_harness','setup_or_engine_failure','feature_dependent_setup','timeout']:
  group[k]+=int(bool(row.get(k))) if k in ['unsupported_harness','setup_or_engine_failure','feature_dependent_setup','timeout'] else row[k]
(out/'summary.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps(summary,indent=2))
