#!/usr/bin/env python3
"""Alternate the public WebAssembly option on one precompiled empty runtime.
Build bench/probes/web_assembly_presence.rs separately with scripts/agent-cargo.sh.
"""
import argparse,hashlib,json,os,random,statistics,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__);p.add_argument('--binary',required=True);p.add_argument('--out',required=True);p.add_argument('--repeats',type=int,default=61);p.add_argument('--cpu',default='3');p.add_argument('--max-load',type=float,default=5);a=p.parse_args()
root=Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True);binary=Path(a.binary).resolve()
scope=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','300','taskset','-c',a.cpu]
for mode in ['off','on']:
 with(root/('prepare-'+mode+'.log')).open('w')as log:subprocess.run(scope+[str(binary),'prepare',str(root/mode),mode],stdout=log,stderr=subprocess.STDOUT,check=True)
rows=[]
for repeat in range(-2,a.repeats):
 for mode in (['off','on']if repeat%2==0 else['on','off']):
  while os.getloadavg()[0]>a.max_load:time.sleep(5)
  counter=root/(str(repeat)+'-'+mode+'.perf');load=os.getloadavg()
  r=subprocess.run(scope+['perf','stat','-x,','-e','instructions:u','-o',str(counter),'--',str(binary),'run',str(root/mode)],capture_output=True,text=True)
  (root/(str(repeat)+'-'+mode+'.log')).write_text(r.stdout+r.stderr)
  if r.returncode:raise RuntimeError((repeat,mode,r.returncode,r.stderr))
  n=next(int(l.split(',')[0])for l in counter.read_text().splitlines()if ',instructions:u,'in l)
  if repeat>=0:rows.append(dict(repeat=repeat,mode=mode,instructions=n,load_before=load,load_after=os.getloadavg()))
 (root/'rows.json').write_text(json.dumps(rows,indent=2)+'\n')
vals={m:[r['instructions']for r in rows if r['mode']==m]for m in ['off','on']};d=[(x-y)/y*100 for x,y in zip(vals['on'],vals['off'])];rng=random.Random(20261115);boot=sorted(statistics.median(rng.choices(d,k=len(d)))for _ in range(10000))
s=dict(binary=str(binary),sha256=hashlib.file_digest(open(binary,'rb'),'sha256').hexdigest(),cpu=a.cpu,repeats=a.repeats,medians={m:statistics.median(v)for m,v in vals.items()},percent=statistics.median(d),ci95=[boot[250],boot[9749]],range={m:[min(v),max(v)]for m,v in vals.items()})
(root/'summary.json').write_text(json.dumps(s,indent=2)+'\n');print(json.dumps(s,indent=2))
