#!/usr/bin/env python3
"""Fixed-period native compiler samples over our generated Wasm shapes.
Generate the input first with code-size.py. No external source is fetched.
"""
import argparse,hashlib,json,os,subprocess
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary',required=True);p.add_argument('--input',required=True)
p.add_argument('--out',required=True);p.add_argument('--cpu',default='3')
p.add_argument('--count',type=int,default=30);p.add_argument('--period',type=int,default=2000003)
a=p.parse_args();out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
binary=Path(a.binary).resolve();source=Path(a.input).read_text().split('const start=performance.now();')[0]
driver=out/'compile.js';driver.write_text(source+'for(let round=0;round<'+str(a.count)+';round++)new WebAssembly.Module(bytes);console.log("COMPILED");\n')
env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(out/'cache'),RAYON_NUM_THREADS='1',FERROSCRIPT_WASM_TRACE='1')
for key in ['FERROSCRIPT_TIER_THRESHOLD','FERROSCRIPT_LAZY']:env.pop(key,None)
scope=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','300','taskset','-c',a.cpu]
cmd=[str(binary),'run',str(driver)]
with(out/'warm.log').open('w')as log:subprocess.run(scope+cmd,env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
(out/'conditions.json').write_text(json.dumps(dict(binary=str(binary),sha256=hashlib.file_digest(open(binary,'rb'),'sha256').hexdigest(),input=a.input,cpu=a.cpu,load=os.getloadavg(),period=a.period,delay_ms=500,count=a.count),indent=2)+'\n')
with(out/'record.log').open('w')as log:subprocess.run(scope+['perf','record','--delay','500','-e','instructions:u','-c',str(a.period),'-o',str(out/'compile.data'),'--',*cmd],env=env,stdout=log,stderr=subprocess.STDOUT,check=True)
with(out/'report.txt').open('w')as log:subprocess.run(['perf','report','--stdio','--no-children','-g','none','--sort','symbol','-i',str(out/'compile.data')],stdout=log,stderr=subprocess.STDOUT,check=True)
print('Compiler profile:',out/'report.txt',flush=True)
