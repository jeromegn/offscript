#!/usr/bin/env python3
"""Original Wasm-to-JS import loops; all binaries/receipts stay under target/."""
import argparse, hashlib, json, os, statistics, subprocess, time
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--tiered-iterations',type=int,default=100000000,help='Long steady-state window amortizes differing JIT warm-up work in zero/work pairs')
p.add_argument('--max-load',type=float,default=5);p.add_argument('--binary',required=True);p.add_argument('--out',required=True)
p.add_argument('--modes',default='native,2,inf');p.add_argument('--kinds',default='i32,f64,void,externref');p.add_argument('--runs',type=int,default=5);p.add_argument('--cpu',default='3')
a=p.parse_args();out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
binary=str(Path(a.binary).resolve());node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
def u(n):
 r=[]
 while True:
  b=n&127;n>>=7;r.append(b|(128 if n else 0))
  if not n:return r
def sec(k,b):return[k,*u(len(b)),*b]
def wasm(kind):
 t={'i32':127,'f64':124,'externref':111}.get(kind);pars=[127,127]if kind=='i32'else[t]if t else[];res=[t]if t else[]
 runpars=[127,111]if kind=='externref'else[127]
 types=[2,96,len(pars),*pars,len(res),*res,96,len(runpars),*runpars,len(res),*res]
 # Locals: counter plus accumulator/last reference. The import is index 0.
 local=[1,2,127]if kind=='i32'else[2,1,127,1,t]if t else[1,1,127]
 i=len(runpars);acc=i+1
 init=[32,0,33,i]
 if kind=='externref':init +=[32,1,33,acc]
 args={'i32':[32,i,65,1,106,65,1], 'f64':[32,i,183], 'void':[], 'externref':[32,1]}[kind]
 body=local+init+[2,64,3,64,32,i,69,13,1]+args+[16,0]
 if t:body +=[33,acc]
 body +=[32,i,65,1,107,33,i,12,0,11,11]+([32,acc]if t else[])+[11]
 names=[4,110,97,109,101,1,14,1,1,11,*b'import_loop']
 return[0,97,115,109,1,0,0,0,*sec(0,names),*sec(1,types),*sec(2,[1,1,101,1,102,0,0]),*sec(3,[1,1]),*sec(7,[1,3,114,117,110,0,1]),*sec(10,[1,*u(len(body)),*body])]
rows=[]
for mode in a.modes.split(','):
 for kind in a.kinds.split(','):
  callback={'i32':'function callback(a,b){return a+b}', 'f64':'function callback(a){return a+0.25}', 'void':'function callback(){}', 'externref':'function callback(a){return a}'}[kind]
  for engine,exe in [('offscript',binary),('node',node)]:
   n=200000 if mode=='inf'and engine=='offscript'else a.tiered_iterations if mode=='2'and engine=='offscript'else 2000000 if engine=='offscript'else 20000000
   # Keep the loop in author Wasm: interpreted callback results do not include
   # an interpreted JS caller loop. Warm the callback before the measured call.
   setup=callback+';var object={x:1};var e=new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array('+json.dumps(wasm(kind))+')),{e:{f:callback}}).exports;function work(n){return e.run(n'+(',object'if kind=='externref'else'')+')}for(var w=0;w<100;w++)work(1000);performance.now();'
   env=dict(os.environ,OFFSCRIPT_CACHE_DIR=str(out/'cache'))
   for k in ['OFFSCRIPT_TIER_THRESHOLD','OFFSCRIPT_LAZY','OFFSCRIPT_PERF_MAP']:env.pop(k,None)
   if mode!='native'and engine=='offscript':env['OFFSCRIPT_TIER_THRESHOLD']=mode
   files={}
   for count in [0,n]:
    f=out/f'{mode}-{kind}-{engine}-{count}.js';f.write_text(setup+f'var start=performance.now();var answer=work({count});console.log("RESULT",answer===object?"object":answer,performance.now()-start);');files[count]=f
   def run(count,stem,measured):
    while os.getloadavg()[0]>a.max_load:time.sleep(5)
    cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','180','taskset','-c',a.cpu]
    counter=out/(stem+'.perf');load=os.getloadavg()
    if measured:cmd+=['perf','stat','-x,','-e','instructions:u','-o',str(counter),'--']
    cmd +=[exe]+(['run']if engine=='offscript'else[])+[str(files[count])]+(['--tiered']if engine=='offscript'and mode!='native'else[])
    r=subprocess.run(cmd,env=env,capture_output=True,text=True,check=True);(out/(stem+'.log')).write_text(r.stdout+r.stderr)
    if not r.stdout.startswith('RESULT '):raise RuntimeError((stem,r.stdout,r.stderr))
    instructions=next(int(l.split(',')[0])for l in counter.read_text().splitlines()if ',instructions:u,'in l)if measured else 0
    return instructions,float(r.stdout.strip().split()[-1]),load
   for count in [0,n]:run(count,f'{mode}-{kind}-{engine}-warm-{count}',False)
   for repeat in range(a.runs):
    values={count:run(count,f'{mode}-{kind}-{engine}-{repeat}-{count}',True)for count in([0,n]if repeat%2==0 else[n,0])}
    row=dict(mode=mode,kind=kind,engine=engine,repeat=repeat,instructions=(values[n][0]-values[0][0])/n,ns=(values[n][1]-values[0][1])*1e6/n,load=[values[c][2]for c in[0,n]]);rows.append(row);print(json.dumps(row),flush=True);(out/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
summary=[]
for mode in a.modes.split(','):
 for kind in a.kinds.split(','):
  for engine in ['offscript','node']:
   rr=[r for r in rows if(r['mode'],r['kind'],r['engine'])==(mode,kind,engine)];summary.append(dict(mode=mode,kind=kind,engine=engine,instructions=statistics.median(r['instructions']for r in rr),ns=statistics.median(r['ns']for r in rr)))
(out/'summary.json').write_text(json.dumps(summary,indent=2)+'\n');(out/'conditions.json').write_text(json.dumps(dict(binary=binary,sha256=hashlib.file_digest(open(binary,'rb'),'sha256').hexdigest(),cpu=a.cpu,runs=a.runs,tiered_iterations=a.tiered_iterations),indent=2)+'\n');print(json.dumps(summary,indent=2))
