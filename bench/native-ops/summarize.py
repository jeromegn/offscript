#!/usr/bin/env python3
"""Reproduce final instruction tables from archived or target JSONL evidence."""
import argparse, gzip, json, math, statistics
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--input',default='target/native-ops');p.add_argument('--out',default='target/native-ops/results.json');a=p.parse_args();root=Path(a.input)
def read(name):
 path=root/name
 if path.exists():text=path.read_text()
 else:text=gzip.decompress(Path(str(path)+'.gz').read_bytes()).decode()
 rows=[json.loads(line) for line in text.splitlines()]
 assert all(r.get('returncode',0)==0 for r in rows), name
 return [r for r in rows if r.get('rep',0)>=0]
def groups(names):
 result={}
 for name in names:
  for r in read(name):result.setdefault((r['label'],r['mode'],Path(r['file']).name),[]).append(r)
 return result
def count(g,label,mode,f):return statistics.median(r['instructions'] for r in g[label,mode,f])
def net(g,label,mode,f):return count(g,label,mode,f)-count(g,label,mode,f.replace('.n.js','.0.js'))
def digest(text):return json.loads(text[text.index('BENCH ')+6:])['digest']
g=groups(['base.jsonl','base-mixed-short.jsonl','final.jsonl']);focused=[]
for mode in ['native','tiered']:
 for label,m,f in sorted(g):
  if label!='nativeops-final' or m!=mode or not f.endswith('.n.js'):continue
  before=net(g,'nativeops-base',mode,f)/262144;after=net(g,label,mode,f)/262144
  focused.append(dict(mode=mode,file=f,before=before,after=after,change_pct=100*(after/before-1)))
g=groups(['base-workloads.jsonl','final-workloads.jsonl']);workloads=[];geomean={}
for mode in ['native','tiered']:
 ratios=[]
 for label,m,f in sorted(g):
  if label!='nativeops-final' or m!=mode or not f.endswith('.n.js'):continue
  before=net(g,'nativeops-base',mode,f);after=net(g,label,mode,f)
  matches=all(digest(r['stdout'])==digest(g['nativeops-base',mode,f][0]['stdout']) for r in g[label,mode,f]);assert matches,(mode,f)
  ratios.append(after/before);workloads.append(dict(mode=mode,file=f,before=before,after=after,change_pct=100*(after/before-1),digest_match=matches))
 geomean[mode]=100*(math.prod(ratios)**(1/len(ratios))-1)
g=groups(['page-repeats.jsonl']);page=[]
for mode in ['native','tiered']:
 b=count(g,'nativeops-base',mode,'page.js');e=count(g,'nativeops-final',mode,'page.js');page.append(dict(mode=mode,before=b,after=e,change_pct=100*(e/b-1)))
g=groups(['ab.jsonl']);ab=[]
for mode in ['native','tiered']:
 for mask in [0,1,3,7]:
  ab.append(dict(mode=mode,mask=mask,ascii_long=net(g,'nativeops-ab'+str(mask),mode,'encode-ascii-long.n.js')/262144,ascii_short=net(g,'nativeops-ab'+str(mask),mode,'encode-ascii-short.n.js')/262144))
compiles=[];rows=read('compile-base.jsonl')+read('compile-base-all.jsonl')+read('compile-final.jsonl')
for f in sorted(set(r['file'] for r in rows)):
 b=[r for r in rows if r['label']=='base' and r['file']==f];e=[r for r in rows if r['label']=='final' and r['file']==f]
 before=statistics.median(r['instructions'] for r in b);after=statistics.median(r['instructions'] for r in e)
 compiles.append(dict(file=Path(f).name,before=before,after=after,change_pct=100*(after/before-1),before_unit_wasm=b[0]['wasm_bytes'],after_unit_wasm=e[0]['wasm_bytes']))
native_compiles=[]
rows=read('native-compile-encoder.jsonl')+read('native-compile.jsonl')
for f in sorted(set(r['file'] for r in rows)):
 values={}
 for label in ['nativeops-base','nativeops-final']:
  pairs=[]
  for rep in range(3):
   cold=next(r for r in rows if r['label']==label and r['file']==f and r['rep']==rep and r['phase']=='cold')
   warm=next(r for r in rows if r['label']==label and r['file']==f and r['rep']==rep and r['phase']=='warm')
   pairs.append(dict(instructions=cold['instructions']-warm['instructions'],cpu_seconds=cold['user_seconds']+cold['system_seconds']-warm['user_seconds']-warm['system_seconds'],cold_peak_rss_kib=cold['maxrss_kib'],cold_load=cold['load'],warm_load=warm['load']))
  values[label]=dict(instructions=statistics.median(r['instructions'] for r in pairs),fastest=min(pairs,key=lambda r:r['cpu_seconds']))
 before=values['nativeops-base'];after=values['nativeops-final']
 native_compiles.append(dict(file=Path(f).name,before=before,after=after,change_pct=100*(after['instructions']/before['instructions']-1)))
result=dict(focused=focused,workloads=workloads,workload_geomean_pct=geomean,page=page,ab=ab,compiles=compiles,native_compiles=native_compiles)
Path(a.out).write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result,indent=2))
