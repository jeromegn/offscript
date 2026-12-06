#!/usr/bin/env python3
"""Original cached memory.buffer getter comparison, with long counter windows."""
import argparse,json,os,statistics,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__);p.add_argument('--binary',required=True);p.add_argument('--out',required=True);p.add_argument('--runs',type=int,default=3);a=p.parse_args();out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True);rows=[]
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
for backing in ['ordinary','wasm']:
 setup='var memory='+('({buffer:new ArrayBuffer(65536)})'if backing=='ordinary'else'new WebAssembly.Memory({initial:1})')+';var buffer=memory.buffer;function work(n){var sum=0;for(var i=0;i<n;i++)sum+=memory.buffer===buffer?1:0;return sum}\n'
 for engine,exe in [('offscript',str(Path(a.binary).resolve())),('node',node)]:
  count=20000000 if engine=='node'else 1000000;files={};env=dict(os.environ,OFFSCRIPT_CACHE_DIR=str(out/'cache'))
  for k in ['OFFSCRIPT_TIER_THRESHOLD','OFFSCRIPT_LAZY','OFFSCRIPT_PERF_MAP']:env.pop(k,None)
  for n in [0,count]:
   f=out/f'{backing}-{engine}-{n}.js';f.write_text(setup+'work(100000);performance.now();var start=performance.now();var answer=work('+str(n)+');console.log("RESULT",answer,performance.now()-start);');files[n]=f
  args=['run']if engine=='offscript'else[]
  for repeat in range(-1,a.runs):
   values={}
   for n in ([0,count]if repeat%2==0 else[count,0]):
    while os.getloadavg()[0]>5:time.sleep(5)
    stem=f'{backing}-{engine}-{repeat}-{n}';counter=out/(stem+'.perf');cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','180','taskset','-c','3','perf','stat','-x,','-e','instructions:u','-o',str(counter),'--',exe,*args,str(files[n])]
    r=subprocess.run(cmd,env=env,capture_output=True,text=True);(out/(stem+'.log')).write_text(r.stdout+r.stderr)
    if r.returncode or not r.stdout.startswith('RESULT '):raise RuntimeError(r.stdout+r.stderr)
    instr=next(int(l.split(',')[0])for l in counter.read_text().splitlines()if ',instructions:u,'in l);values[n]=(instr,float(r.stdout.strip().split()[-1]))
   if repeat<0:continue
   row=dict(backing=backing,engine=engine,repeat=repeat,instructions=(values[count][0]-values[0][0])/count,ns=values[count][1]*1e6/count,load=os.getloadavg());rows.append(row);print(row,flush=True);(out/'results.json').write_text(json.dumps(rows,indent=2))
summary=[]
for backing in ['ordinary','wasm']:
 for engine in ['offscript','node']:
  r=[x for x in rows if(x['backing'],x['engine'])==(backing,engine)];summary.append(dict(backing=backing,engine=engine,instructions=statistics.median(x['instructions']for x in r),ns=statistics.median(x['ns']for x in r)))
(out/'summary.json').write_text(json.dumps(summary,indent=2));print(json.dumps(summary,indent=2))
