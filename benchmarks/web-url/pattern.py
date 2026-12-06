#!/usr/bin/env python3
"""Run URLPattern's upstream JSON cases with an original standalone driver."""
import json,pathlib,os,subprocess,argparse
p=argparse.ArgumentParser();p.add_argument('--node',action='store_true');a=p.parse_args()
root=pathlib.Path('target/web-url/wpt');data=json.loads((root/'urlpatterntestdata.json').read_text())
source=r'''
const components=['protocol','username','password','hostname','port','pathname','search','hash'];
const order={protocol:[],hostname:['protocol'],port:['protocol','hostname'],username:[],password:[],pathname:['protocol','hostname','port'],search:['protocol','hostname','port','pathname'],hash:['protocol','hostname','port','pathname','search']};
function same(actual,expected,path){if(expected&&typeof expected==='object'){if(!actual||typeof actual!=='object')throw Error(path+' not object');const a=Object.keys(actual).sort(),b=Object.keys(expected).sort();if(a.join('|')!==b.join('|'))throw Error(path+' keys '+a+' != '+b);for(const k of b)same(actual[k],expected[k],path+'.'+k);}else if(!Object.is(actual,expected))throw Error(path+': '+String(actual)+' != '+String(expected));}
function expectedPattern(t,k){if(t.expected_obj&&k in t.expected_obj)return t.expected_obj[k];if((t.exactly_empty_components||[]).includes(k))return '';const input=t.pattern[0];if(input&&typeof input==='object'){if(input[k])return input[k];if(order[k].some(x=>x in input))return '*';}let b=input&&typeof input==='object'?input.baseURL:undefined;if(!b&&typeof t.pattern[1]==='string')b=t.pattern[1];if(b&&k!=='username'&&k!=='password'){const u=new URL(b);if(k==='protocol')return u.protocol.slice(0,-1);if(k==='search'||k==='hash')return u[k].slice(1);return u[k];}return '*';}
const failures=[];let passed=0;
for(let index=0;index<data.length;index++){const t=data[index];try{
 let p;try{p=new URLPattern(...t.pattern);}catch(e){if(t.expected_obj==='error'&&e instanceof TypeError){passed++;continue;}throw Error('constructor '+e.name+': '+e.message);}
 if(t.expected_obj==='error')throw Error('constructor accepted invalid pattern');
 for(const k of components)same(p[k],expectedPattern(t,k),'pattern.'+k);
 if(t.expected_match==='error'){for(const method of ['test','exec']){let caught=false;try{p[method](...t.inputs)}catch(e){if(!(e instanceof TypeError))throw e;caught=true;}if(!caught)throw Error(method+' did not throw');}passed++;continue;}
 same(p.test(...t.inputs),!!t.expected_match,'test');const actual=p.exec(...t.inputs);
 if(!t.expected_match){same(actual,t.expected_match,'exec');passed++;continue;}
 if(!actual)throw Error('missing exec result');const inputs=t.expected_match.inputs||t.inputs;same(actual.inputs.length,inputs.length,'inputs.length');
 for(let i=0;i<inputs.length;i++){if(typeof inputs[i]==='string')same(actual.inputs[i],inputs[i],'inputs['+i+']');else for(const k of components)same(actual.inputs[i][k],inputs[i][k],'inputs['+i+'].'+k);}
 for(const k of components){let expected=t.expected_match[k];if(!expected){expected={input:'',groups:{}};if(!(t.exactly_empty_components||[]).includes(k))expected.groups['0']='';}
  for(const key of Object.keys(expected.groups))if(expected.groups[key]===null)expected.groups[key]=undefined;same(actual[k],expected,k);
 }passed++;
}catch(e){failures.push({index,test:t,error:String(e)});}}
console.log(JSON.stringify({file:'urlpatterntestdata.json',passed,failed:failures.length,failures}));
'''
driver=root/'urlpattern-driver.js';driver.write_text('const data=JSON.parse('+json.dumps(json.dumps(data,ensure_ascii=True))+');\n'+source)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
cmd=[node] if a.node else ['target/test262/offscript','run']
env=dict(os.environ,OFFSCRIPT_CACHE_DIR=str(root.resolve()/'cache'))
r=subprocess.run(cmd+[str(driver)],capture_output=True,text=True,env=env,timeout=600)
out=root/('urlpattern-'+('node' if a.node else 'offscript')+'-result.json');out.with_suffix('.log').write_text(r.stdout+r.stderr)
if r.returncode or not r.stdout.strip():raise RuntimeError(r.stderr[-2000:])
res=json.loads(r.stdout);out.write_text(json.dumps(res,indent=2)+'\n');print(res['passed'],res['failed'])
