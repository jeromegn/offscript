#!/usr/bin/env python3
"""Run upstream JSON data with an original, browser-free assertion driver.
Data is fetched into target/ only; no upstream implementation/harness is used.
"""
import json,pathlib,subprocess,os,argparse,urllib.request
p=argparse.ArgumentParser();p.add_argument('--engine',default='target/test262/offscript');p.add_argument('--node',action='store_true');p.add_argument('--files',nargs='*',default=['urltestdata','setters_tests','toascii','percent-encoding','IdnaTestV2']);a=p.parse_args()
root=pathlib.Path('target/web-url/wpt');root.mkdir(parents=True,exist_ok=True)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
runner=r'''
let passed=0,failed=0;const failures=[];
function check(test){let diffs=[];try{
 if(FILE==='urltestdata'){
  let u;try{u=new URL(test.input,test.base===null?undefined:test.base)}catch(e){if(test.failure)return [];return ['threw '+e.name];}
  if(test.failure)return ['expected failure'];
  for(const k of ['href','origin','protocol','username','password','host','hostname','port','pathname','search','hash']) if(k in test&&u[k]!==test[k])diffs.push(k+': '+JSON.stringify(u[k])+' != '+JSON.stringify(test[k]));
 }else if(FILE==='setters_tests'){
  const u=new URL(test.href);u[test.attribute]=test.new_value;
  for(const k of Object.keys(test.expected))if(u[k]!==test.expected[k])diffs.push(k+': '+JSON.stringify(u[k])+' != '+JSON.stringify(test.expected[k]));
 }else if(FILE==='toascii'||FILE==='IdnaTestV2'){
  let u;try{u=new URL('https://'+test.input+'/')}catch(e){if(test.output===null)return [];return ['threw '+e.name];}
  if(test.output===null)return ['expected failure'];if(u.hostname!==test.output)diffs.push('hostname '+JSON.stringify(u.hostname)+' != '+JSON.stringify(test.output));
 }else if(FILE==='percent-encoding'){
  const u=new URL('https://example.org/?'+test.input);if(u.search.slice(1)!==test.output['utf-8'])diffs.push(u.search+' != '+test.output['utf-8']);
 }
}catch(e){diffs.push('exception '+e.name+': '+e.message)}return diffs;}
for(let i=0;i<data.length;i++){const t=data[i];if(typeof t==='string'||(FILE==='IdnaTestV2'&&t.input===''))continue;const diffs=check(t);if(diffs.length){failed++;failures.push({index:i,test:t,diffs});}else passed++;}
console.log(JSON.stringify({file:FILE,passed,failed,failures}));
'''
for name in a.files:
 path=root/(name+'.json')
 if not path.exists():
  prefix='urlpattern' if name=='urlpatterntestdata' else 'url'
  path.write_bytes(urllib.request.urlopen(f'https://raw.githubusercontent.com/web-platform-tests/wpt/master/{prefix}/resources/{name}.json',timeout=30).read())
 data=json.loads(path.read_text())
 if name=='setters_tests':data=[dict(t,attribute=k) for k,vs in data.items() if k!='comment' for t in vs]
 script=root/(name+'-driver.js');script.write_text('const FILE='+json.dumps(name)+';const data=JSON.parse('+json.dumps(json.dumps(data,ensure_ascii=True))+');\n'+runner)
 cmd=[node] if a.node else [a.engine,'run']
 env=dict(os.environ,OFFSCRIPT_CACHE_DIR=str(root.resolve()/'cache'))
 r=subprocess.run(cmd+[str(script)],capture_output=True,text=True,env=env,timeout=600)
 out=root/(name+('-node' if a.node else '-offscript')+'-result.json')
 if r.returncode:out.with_suffix('.log').write_text(r.stdout+r.stderr);raise RuntimeError(r.stderr[-3000:])
 out.write_text(r.stdout);res=json.loads(r.stdout);print(name,res['passed'],res['failed'],flush=True)
