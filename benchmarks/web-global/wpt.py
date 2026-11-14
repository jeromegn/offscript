#!/usr/bin/env python3
"""Small, original testharness subset for browser-free WPT selections.
Fetched suite files and generated scripts stay under target/web-global/wpt.
This is not the WPT browser harness: record unsupported/pending tests separately.
"""
import argparse,json,pathlib,re,subprocess,selectors,time
p=argparse.ArgumentParser();p.add_argument('files',nargs='+');p.add_argument('--binary',default='target/test262/ferroscript');p.add_argument('--out',required=True);p.add_argument('--filter',default='');a=p.parse_args()
root=pathlib.Path('target/web-global/wpt-runs');root.mkdir(parents=True,exist_ok=True)
shim=r'''
var __wptNext=0;
function assert_true(x,m){if(x!==true)throw Error(m||'expected true')}
function assert_false(x,m){if(x!==false)throw Error(m||'expected false')}
function assert_equals(x,y,m){if(!Object.is(x,y))throw Error(m||('not equal: '+x+' / '+y))}
function assert_not_equals(x,y,m){if(Object.is(x,y))throw Error(m||'equal')}
function assert_array_equals(x,y,m){assert_equals(x.length,y.length,m);for(let i=0;i<x.length;i++)assert_equals(x[i],y[i],m)}
function assert_throws_js(C,f,m){let caught=false;try{f()}catch(e){caught=true;assert_true(e instanceof C,m)}assert_true(caught,m)}
function assert_throws_dom(n,f,m){let caught=false;try{f()}catch(e){caught=true;if(typeof n==='number')assert_equals(e.code,n,m);else if(n.includes('_')&&n===n.toUpperCase())assert_equals(e.code,DOMException[n],m);else assert_equals(e.name,n,m)}assert_true(caught,m)}
function assert_greater_than(x,y,m){assert_true(x>y,m)}
function assert_greater_than_equal(x,y,m){assert_true(x>=y,m)}
function assert_less_than(x,y,m){assert_true(x<y,m)}
function assert_less_than_equal(x,y,m){assert_true(x<=y,m)}
function importScripts(name){if(name!=='/resources/testharness.js')throw Error('unsupported importScripts '+name)}
function EventWatcher(t,target,types){
 var pending=null;
 if(typeof types==='string')types=[types];
 for(const type of types){const listener=function(e){if(pending){const resolve=pending;pending=null;resolve(e)}};
 target.addEventListener(type,listener);t.add_cleanup(function(){target.removeEventListener(type,listener)})}
 this.wait_for=function(type){return new Promise(function(resolve){pending=resolve})};
}
function assert_approx_equals(x,y,t,m){assert_true(Math.abs(x-y)<=t,m)}
function assert_unreached(m){throw Error(m||'unreached')}
function __wptTest(name){var done=false,cleanups=[],id=++__wptNext;console.log('REGISTER',id,name);return {
 done:function(){if(done)return;done=true;for(let f of cleanups)f();console.log('PASS',id,name)},
 step:function(f){if(done)return;try{return f()}catch(e){done=true;console.log('FAIL',id,name,String(e))}},
 step_func:function(f){var t=this;return function(){var that=this,args=arguments;return t.step(function(){return f.apply(that,args)})}},
 step_timeout:function(f,ms){var t=this;return setTimeout(t.step_func(function(){return f.call(t)}),ms)},
 step_func_done:function(f){var t=this;return t.step_func(function(){if(f)f.apply(this,arguments);t.done()})},
 unreached_func:function(m){return this.step_func(function(){assert_unreached(m)})},
 add_cleanup:function(f){cleanups.push(f)},
 }}
function test(f,name){var t=__wptTest(name);t.step(function(){f.call(t,t);t.done()})}
function async_test(f,name){if(typeof f!=='function')return __wptTest(f);var t=__wptTest(name);t.step(function(){f.call(t,t)});return t}
var __wptChain=Promise.resolve();
function promise_test(f,name){var t=__wptTest(name);__wptChain=__wptChain.then(function(){return Promise.resolve().then(function(){return f(t)}).then(function(){t.done()},t.step_func(function(e){throw e}))})}
function step_timeout(f,ms){return setTimeout(f,ms)}
var __wptSingle=null;
function setup(options){if(options&&options.single_test)__wptSingle=__wptTest("single test")}
function done(){if(__wptSingle)__wptSingle.done()}
'''
rows=[]
for index,file in enumerate(a.files):
 source=pathlib.Path(file).read_text()
 if file.endswith(('.html','.htm')):
  source='\n'.join(body for attrs,body in re.findall(r'<script([^>]*)>(.*?)</script>',source,re.S|re.I) if not re.search(r'\bsrc\s*=',attrs,re.I))
 filtered=shim
 if a.filter:
  guard='if(!String(name).includes('+json.dumps(a.filter)+'))return;'
  filtered=filtered.replace('function test(f,name){','function test(f,name){'+guard).replace('function async_test(f,name){','function async_test(f,name){'+guard).replace('function promise_test(f,name){','function promise_test(f,name){'+guard)
 script=root/f'{index}.js';script.write_text(filtered+'\n'+source+'\nconsole.log("HARNESS_REGISTERED");\n')
 try:
  proc=subprocess.Popen([str(pathlib.Path(a.binary).resolve()),'run',str(script)],stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
  selector=selectors.DefaultSelector();selector.register(proc.stdout,selectors.EVENT_READ)
  output='';registered=False;stopped=False;deadline=time.monotonic()+60
  while proc.poll() is None:
   if time.monotonic()>deadline:proc.kill();raise subprocess.TimeoutExpired(proc.args,60,output)
   for key,_ in selector.select(.1):
    chunk=__import__('os').read(key.fileobj.fileno(),65536)
    output+=chunk.decode(errors='replace')
   registered='HARNESS_REGISTERED' in output
   count=len(re.findall(r'^REGISTER ',output,re.M))
   finished=len(re.findall(r'^(?:PASS|FAIL) ',output,re.M))
   if registered and count>0 and finished==count:
    stopped=True;proc.terminate();break
  output+=(proc.communicate(timeout=5)[0] or b'').decode(errors='replace')
  row={'file':file,'exit':proc.returncode,'stopped_after_completion':stopped,'registered':len(re.findall(r'^REGISTER ',output,re.M)),'passed':len(re.findall(r'^PASS ',output,re.M)),'failed':len(re.findall(r'^FAIL ',output,re.M))}
  row['pending']=row['registered']-row['passed']-row['failed']
  (root/f'{index}.log').write_text(output)
 except subprocess.TimeoutExpired as e:
  proc.kill();proc.communicate();output=e.output or ''
  if isinstance(output,bytes):output=output.decode(errors='replace')
  (root/f'{index}.log').write_text(output)
  row={'file':file,'timeout':True,'registered':len(re.findall(r'^REGISTER ',output,re.M)),'passed':len(re.findall(r'^PASS ',output,re.M)),'failed':len(re.findall(r'^FAIL ',output,re.M))}
 rows.append(row);print(json.dumps(row),flush=True)
pathlib.Path(a.out).write_text(json.dumps(rows,indent=2)+'\n')
