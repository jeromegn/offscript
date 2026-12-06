#!/usr/bin/env python3
"""Use the Streams WPT shim; external sources and generated bundles stay in target/."""
import argparse,json,pathlib,re,subprocess,os,base64
p=argparse.ArgumentParser();p.add_argument('--engine',default='target/test262/offscript');p.add_argument('--out',default='target/web-compress/wpt');p.add_argument('--timeout',type=int,default=240);p.add_argument('--mode',choices=['native','tiered','interpreter'],default='native');a=p.parse_args()
root=pathlib.Path('target/web-streams/wpt').resolve();out=pathlib.Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
shim=pathlib.Path('benchmarks/web-streams/wpt-shim.js').read_text()
# These are test-data and transfer adapters, not implementations of the
# absent WebAssembly JS or Crypto APIs. No browser-specific assertions use them.
adapters='''
if (typeof WebAssembly === 'undefined') globalThis.WebAssembly = {Memory: class {constructor(options){this.buffer=new SharedArrayBuffer(65536);}}};
if (typeof crypto === 'undefined') globalThis.crypto = {getRandomValues(view){let x=123456789;for(let i=0;i<view.length;i++){x^=x<<13;x^=x>>>17;x^=x<<5;view[i]=x&255;}return view;}};
if (typeof postMessage === 'undefined') globalThis.postMessage=function(value, origin, transfers){structuredClone(value,{transfer:transfers});};
'''
# Only the WebIDLParser/browser harness is excluded. Static media is fetched
# into target/ and supplied as Responses without needing a network host hook.
skip={'idlharness.https.any.js':'requires full browser WebIDL harness'}
media={path.name:base64.b64encode(path.read_bytes()).decode() for path in (root/'media').glob('*') if path.is_file()}
media_adapter='globalThis.fetch=async function(path){const files='+json.dumps(media)+";const name=path.slice(path.lastIndexOf('/')+1);if(files[name]===undefined)throw new Error('Unknown WPT resource');return new Response(typeof Buffer==='function'?Buffer.from(files[name],'base64'):Uint8Array.fromBase64(files[name]));};\n"

if 'node' in a.engine:
 skip.update({'compression-with-detach.any.js':'pinned Node aborts in native zlib bounds assertion (recorded in initial run)', 'decompression-with-detach.any.js':'pinned Node aborts in native zlib bounds assertion (recorded in initial run)'})
rows=[]
for path in sorted((root/'compression').glob('*.js')):
 if path.name in skip:
  rows.append({'path':path.name,'skipped':skip[path.name]});continue
 seen=set();sources=[]
 def include(file):
  file=file.resolve()
  if file in seen:return
  seen.add(file);text=file.read_text()
  for relative in re.findall(r'^// META: script=(.*)$',text,re.M):include(root/relative.lstrip('/') if relative.startswith('/') else file.parent/relative)
  sources.append(text)
 try:
  include(path);bundle=out/path.name;bundle.write_text("'use strict';\n"+shim+'\n'+adapters+'\n'+(media_adapter if 'fetch(' in path.read_text() else '')+'\n'.join(sources)+'\nif(typeof pako === \'undefined\' && typeof module === \'object\')globalThis.pako=module.exports;\n__wptRun();\n')
  offscript='offscript' in a.engine;command=[str(pathlib.Path(a.engine).resolve())]+(['run'] if offscript else [])+[str(bundle)]
  env=dict(os.environ)
  if offscript and a.mode!='native':command+=['--tiered'];env['OFFSCRIPT_TIER_THRESHOLD']='2' if a.mode=='tiered' else 'inf'
  result=subprocess.run(command,env=env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=a.timeout)
  bundle.with_suffix('.log').write_text(result.stdout)
  row={'path':path.name,'passed':len(re.findall(r'^PASS ',result.stdout,re.M)),'failed':len(re.findall(r'^FAIL ',result.stdout,re.M)),'complete':bool(re.search(r'RESULT \d+ \d+ \d+',result.stdout)),'exit':result.returncode}
 except Exception as e:row={'path':path.name,'error':str(e)}
 rows.append(row);print(json.dumps(row),flush=True);(out/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
print('TOTAL',sum(r.get('passed',0) for r in rows),sum(r.get('failed',0) for r in rows),len(skip))
