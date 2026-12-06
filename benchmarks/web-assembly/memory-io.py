#!/usr/bin/env python3
"""Original ordinary/external typed-array loop comparison; no external inputs."""
import argparse,json,os,statistics,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__);p.add_argument('--binary',required=True);p.add_argument('--out',required=True);p.add_argument('--runs',type=int,default=5);p.add_argument('--cpu',default='3');a=p.parse_args();out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True);binary=str(Path(a.binary).resolve());rows=[]
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
for ty in ['Uint8Array','Float64Array']:
 for backing in ['ordinary','wasm']:
  count=1000000;buffer='new ArrayBuffer(8388608)'if backing=='ordinary'else'new WebAssembly.Memory({initial:128}).buffer'
  setup='var buffer='+buffer+';var array=new '+ty+'(buffer);function work(n){var sum=0;for(var i=0;i<n;i++){array[i]=i*0.25;sum+=array[i]}return sum}for(var w=0;w<100;w++)work(1000);'
  for engine,exe in [('offscript',binary),('node',node)]:
   env=dict(os.environ,OFFSCRIPT_CACHE_DIR=str(out/'cache'))
   for k in ['OFFSCRIPT_TIER_THRESHOLD','OFFSCRIPT_LAZY','OFFSCRIPT_PERF_MAP']:env.pop(k,None)
   rounds=50 if engine=='node'else 10
   warm=10000 if engine=='node'else 1000
   files={}
   for n in [0,count]:
    f=out/f'{ty}-{backing}-{engine}-{n}.js'
    prefix=setup.replace('w<100;',f'w<{warm};')
    f.write_text(prefix+f'performance.now();var start=performance.now();var answer=0;for(var q=0;q<{rounds};q++)answer+=work({n});console.log("RESULT",answer,performance.now()-start);');files[n]=f
   args=['run']if engine=='offscript'else[]
   for n,f in files.items():subprocess.run(['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','180','taskset','-c',a.cpu,exe,*args,str(f)],env=env,stdout=subprocess.DEVNULL,check=True)
   for repeat in range(a.runs):
    values={};loads=[]
    for n in ([0,count]if repeat%2==0 else[count,0]):
     while os.getloadavg()[0]>5:time.sleep(5)
     loads.append(os.getloadavg());stem=f'{ty}-{backing}-{engine}-{repeat}-{n}';perf=out/(stem+'.perf')
     r=subprocess.run(['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','180','taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u','-o',str(perf),'--',exe,*args,str(files[n])],env=env,capture_output=True,text=True)
     (out/(stem+'.log')).write_text(r.stdout+r.stderr)
     if r.returncode or not r.stdout.startswith('RESULT '):raise RuntimeError((stem,r.returncode,r.stdout,r.stderr))
     counter=next(int(line.split(',')[0])for line in perf.read_text().splitlines()if ',instructions:u,'in line)
     values[n]=(counter,float(r.stdout.strip().split()[-1]))
    row=dict(type=ty,backing=backing,engine=engine,repeat=repeat,iterations=count*rounds,instructions=(values[count][0]-values[0][0])/(count*rounds),ns=values[count][1]*1e6/(count*rounds),load=loads);rows.append(row);print(json.dumps(row),flush=True);(out/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
summary=[]
for ty in ['Uint8Array','Float64Array']:
 for backing in ['ordinary','wasm']:
  for engine in ['offscript','node']:
   r=[v for v in rows if(v['type'],v['backing'],v['engine'])==(ty,backing,engine)];summary.append(dict(type=ty,backing=backing,engine=engine,instructions=statistics.median(v['instructions']for v in r),ns=statistics.median(v['ns']for v in r)))
(out/'summary.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps(summary,indent=2))
