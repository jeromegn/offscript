#!/usr/bin/env python3
"""Minimal original synchronous WPT shim; tests stay under target/."""
import pathlib,subprocess,json,os,argparse
parser=argparse.ArgumentParser();parser.add_argument('--pattern',action='store_true');args=parser.parse_args()
root=pathlib.Path('target/web-url/wpt');src=root/('urlpattern-tests' if args.pattern else 'url-tests');results=[]
shim=r'''
const __results={passed:0,failed:0,skipped:0,failures:[]};
function test(fn,name){try{fn({add_cleanup(){}});__results.passed++;}catch(e){if(e instanceof ReferenceError&&/FormData|Request|Response/.test(String(e))){__results.skipped++;return;}__results.failed++;__results.failures.push({name,error:String(e),stack:e.stack});}}
function promise_test(fn,name){try{const result=fn();if(result&&typeof result.then==='function'){__results.skipped++;}else __results.passed++;}catch(e){if(e instanceof ReferenceError&&/FormData|Request|Response/.test(String(e))){__results.skipped++;return;}__results.failed++;__results.failures.push({name,error:String(e)});}}
function assert_implements(x,m){assert_true(!!x,m);}
function assert_true(x,m){if(x!==true)throw Error(m||'expected true, got '+x);}
function assert_false(x,m){if(x!==false)throw Error(m||'expected false, got '+x);}
function assert_equals(a,b,m){if(!Object.is(a,b))throw Error((m||'')+' got '+String(a)+' expected '+String(b));}
function assert_not_equals(a,b,m){if(Object.is(a,b))throw Error(m||'unexpected equality');}
function assert_array_equals(a,b,m){assert_equals(a.length,b.length,m);for(let i=0;i<a.length;i++)assert_equals(a[i],b[i],m+' ['+i+']');}
function assert_throws_js(C,fn,m){let caught=false;try{fn()}catch(e){caught=true;if(!(e instanceof C))throw Error((m||'')+' wrong error '+e)}if(!caught)throw Error((m||'')+' expected '+C.name);}
function assert_throws_exactly(value,fn,m){let caught=false;try{fn()}catch(e){caught=true;assert_equals(e,value,m)}if(!caught)throw Error(m||'expected throw');}
function assert_unreached(m){throw Error(m||'unreachable');}
function format_value(x){return String(x);}
var self=globalThis;self.GLOBAL={isWindow(){return false}};function done(){};function assert_throws_dom(name,fn){try{fn()}catch(e){assert_equals(e.name,name);return;}throw Error("expected "+name);}
'''
env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root.resolve()/'cache'))
for path in sorted(src.glob('*.any.js')):
 if 'idlharness' in path.name or 'tentative' in path.name or 'fetch(' in path.read_text():continue
 if args.pattern and path.name not in ['urlpattern-constructor.any.js','urlpattern-hasregexpgroups.any.js']:continue
 text=path.read_text()
 if args.pattern and 'hasregexpgroups' in path.name:text+='\n'+(src/'urlpattern-hasregexpgroups-tests.js').read_text()
 driver=root/(path.name+'.driver.js');driver.write_text(shim+'\n'+text+'\nconsole.log(JSON.stringify(__results));\n')
 r=subprocess.run(['target/test262/ferroscript','run',str(driver)],env=env,capture_output=True,text=True,timeout=180)
 try:res=json.loads(r.stdout.strip().splitlines()[-1])
 except Exception:res={'passed':0,'failed':1,'error':r.stderr+r.stdout}
 res['file']=path.name;results.append(res);print(path.name,res.get('passed'),res.get('failed'),res.get('skipped'),flush=True)
(root/('pattern-any-results.json' if args.pattern else 'any-results.json')).write_text(json.dumps(results,indent=2)+'\n')
