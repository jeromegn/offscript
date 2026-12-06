#!/usr/bin/env python3
"""Original reproducible Wasm encodings; scalar boundary counters in three modes.
Inputs, logs and perf counters remain in target/. Builds are separate.
"""
import argparse,json,os,statistics,struct,subprocess,time,hashlib
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__);p.add_argument('--tiered-iterations',type=int,default=100000000,help='Amortize JIT warm-up subtraction noise');p.add_argument('--instructions-only',action='store_true',help='Discard timing on a busy host');p.add_argument('--binary',required=True);p.add_argument('--out',required=True);p.add_argument('--modes',default='native,2,inf');p.add_argument('--kinds',default='i32,f64,void,externref');p.add_argument('--runs',type=int,default=3);p.add_argument('--cpu',default='3');p.add_argument('--max-load',type=float,default=5);p.add_argument('--node-no-inline',action='store_true',help='Disable Node JS-to-Wasm wrapper/body inlining for a boundary control');p.add_argument('--identity-control',action='store_true',help='Use an ordinary JS identity function; select only externref');a=p.parse_args();out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True);binary=str(Path(a.binary).resolve());node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
(out/'conditions.json').write_text(json.dumps(dict(binary=binary,binary_sha256=hashlib.file_digest(open(binary,'rb'),'sha256').hexdigest(),node=node,node_sha256=hashlib.file_digest(open(node,'rb'),'sha256').hexdigest(),cpu=a.cpu,modes=a.modes,kinds=a.kinds,runs=a.runs,max_load=a.max_load,tiered_iterations=a.tiered_iterations,node_no_inline=a.node_no_inline,identity_control=a.identity_control,instructions_only=a.instructions_only),indent=2)+'\n')
def u(n):
 r=[]
 while True:
  b=n&127;n>>=7;r.append(b|(128 if n else 0))
  if not n:return r
def sec(k,b):return [k,*u(len(b)),*b]
def name(s):return [*u(len(s)),*s.encode()]
def export(s,k,n):return [*name(s),k,*u(n)]
def module(kind):
 params,result,code={'i32':([127,127],[127],[32,0,32,1,106]),'f64':([124],[124],[32,0,68,*struct.pack('<d',0.5),160]),'void':([],[],[35,0,65,1,106,36,0]),'externref':([111],[111],[32,0])}[kind]
 body=[0,*code,11];b=[0,97,115,109,1,0,0,0,*sec(1,[1,96,*u(len(params)),*params,*u(len(result)),*result]),*sec(3,[1,0])]
 if kind=='void':b+=sec(6,[1,127,1,65,0,11])
 b+=sec(7,[2 if kind=='void'else 1,*export('f',0,0),*(export('g',3,0)if kind=='void'else[])])+sec(10,[1,*u(len(body)),*body]);return b
rows=[]
for mode in a.modes.split(','):
 for kind in a.kinds.split(','):
  expression={'i32':'sum+=e.f(i&1023,1)','f64':'sum+=e.f((i&1023)+0.25)','void':'e.f()','externref':'sum+=e.f(object)===object?1:0'}[kind]
  result='e.g.value'if kind=='void'else'sum'
  prelude='var e=new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array('+json.dumps(module(kind))+'))).exports;var object={x:1};\nfunction work(n){var sum=0;for(var i=0;i<n;i++){'+expression+'}return '+result+'}\n'
  if a.identity_control:
   if kind!='externref':raise ValueError('--identity-control requires --kinds externref')
   prelude='var e={f:function identityControl(x){return x}};var object={x:1};\nfunction work(n){var sum=0;for(var i=0;i<n;i++){'+expression+'}return '+result+'}\n'
  for engine,exe in [('offscript',binary),('node',node)]:
   # Node's long window makes optimizing-worker/GC/startup subtraction noise
   # negligible, including beside the deliberately slower interpreter control.
   count=50000000 if engine=='node'else(200000 if mode=='inf'else a.tiered_iterations if mode=='2'else 2000000)
   warm=10000 if engine=='node'else(2 if mode=='inf'else 1000)
   files={}
   for n in [0,count]:
    f=out/f'{mode}-{kind}-{engine}-{n}.js';f.write_text(prelude+f'for(var w=0;w<{warm};w++)work(1000);performance.now();var start=performance.now();var answer=work({n});console.log("RESULT",answer,performance.now()-start);\n');files[n]=f
   env=dict(os.environ,OFFSCRIPT_CACHE_DIR=str(out/'cache'))
   for k in ['OFFSCRIPT_TIER_THRESHOLD','OFFSCRIPT_LAZY','OFFSCRIPT_PERF_MAP']:env.pop(k,None)
   if mode!='native'and engine=='offscript':env['OFFSCRIPT_TIER_THRESHOLD']=mode
   args=['run']if engine=='offscript'else(['--no-turbo-inline-js-wasm-calls']if a.node_no_inline else[]);tail=['--tiered']if engine=='offscript'and mode!='native'else[]
   for n,f in files.items():
    subprocess.run(['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','180','taskset','-c',a.cpu,exe,*args,str(f),*tail],env=env,stdout=subprocess.DEVNULL,check=True)
   for repeat in range(a.runs):
    values={};loads=[]
    for n in ([0,count]if repeat%2==0 else[count,0]):
     while os.getloadavg()[0]>a.max_load:time.sleep(5)
     loads.append(os.getloadavg());stem=f'{mode}-{kind}-{engine}-{repeat}-{n}';perf=out/(stem+'.perf')
     r=subprocess.run(['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','180','taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','-o',str(perf),'--',exe,*args,str(files[n]),*tail],env=env,capture_output=True,text=True)
     (out/(stem+'.log')).write_text(r.stdout+r.stderr)
     if r.returncode or not r.stdout.startswith('RESULT '):raise RuntimeError((stem,r.returncode,r.stdout,r.stderr))
     counter=next(int(line.split(',')[0])for line in perf.read_text().splitlines()if ',instructions:u,'in line)
     values[n]=(counter,float(r.stdout.strip().split()[-1]))
    row=dict(mode=mode,kind=kind,engine=engine,repeat=repeat,iterations=count,warmup_calls=warm*1000,instructions=(values[count][0]-values[0][0])/count,ns=None if a.instructions_only else values[count][1]*1e6/count,load=loads);rows.append(row);print(json.dumps(row),flush=True);(out/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
summary=[]
for mode in a.modes.split(','):
 for kind in a.kinds.split(','):
  for engine in ['offscript','node']:
   r=[x for x in rows if (x['mode'],x['kind'],x['engine'])==(mode,kind,engine)];summary.append(dict(mode=mode,kind=kind,engine=engine,instructions=statistics.median(x['instructions']for x in r),ns=None if a.instructions_only else statistics.median(x['ns']for x in r)))
(out/'summary.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps(summary,indent=2))
