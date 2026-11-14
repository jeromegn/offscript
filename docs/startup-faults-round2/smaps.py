#!/usr/bin/env python3
"""Phase residency and read/write-again bounds from clear_refs smaps snapshots.
Referenced includes writes and shared-page state: these are upper bounds.
"""
import pathlib,re,json,sys
from measure import ROOT,P
T=ROOT/'target/startup-faults-round2';source=sys.argv[1]if len(sys.argv)>1 else'refs';out={}
for case in P:
 rows=[]
 for d in sorted((T/source).glob(case+'.*')):
  err=(d/'stderr').read_text();regions=[]
  for m in re.finditer(r'linear range: (0x[0-9a-f]+) \+ (0x[0-9a-f]+)',err):
   lo,n=int(m[1],16),int(m[2],16)
   if n:regions.append((lo,lo+n,'linear memory'))
  m=re.search(r'GC base: (0x[0-9a-f]+), space ranges: Some\(\[\((\d+), (\d+)\), \((\d+), (\d+)\)\]\)',err)
  if m:
   base=int(m[1],16);regions=[(base+int(m[a]),base+int(m[a])+int(m[a+1]),label)for a,label in [(2,'GC nursery'),(4,'GC old space')]]+[(base,base+max(int(m[2])+int(m[3]),int(m[4])+int(m[5])),'GC heap combined VMA')]+regions
  phases={}
  for f in sorted(d.glob('*.phase')):
   phase=f.read_text();cats={}
   for block in re.split(r'(?=^[0-9a-f]+-[0-9a-f]+ )',f.with_suffix('.smaps').read_text(),flags=re.M):
    if not block.strip():continue
    head=block.splitlines()[0];lo,hi=(int(n,16)for n in head.split()[0].split('-'))
    values={k:int(v)for k,v in re.findall(r'^(Rss|Anonymous|Private_Dirty|Referenced):\s+(\d+)',block,re.M)}
    typ=next((label for a,b,label in regions if a<=lo and hi<=b),None)
    if typ=='linear memory':typ='linear: placed script'if'.lazy-link'in head else'linear: runtime image'if'.cwasm'in head else'linear: anonymous'
    if typ is None:typ='native unit image'if'.cwasm'in head and'unit-'in head else'runtime native image'if'.cwasm'in head else'placed script/header file'if'.lazy-link'in head else'ELF / libraries'if'/bin/'in head or'/nix/store/'in head else'other anonymous / host'
    c=cats.setdefault(typ,{'rss_kib':0,'anon_kib':0,'dirty_kib':0,'referenced_kib':0})
    for k,v in [('rss_kib','Rss'),('anon_kib','Anonymous'),('dirty_kib','Private_Dirty'),('referenced_kib','Referenced')]:c[k]+=values.get(v,0)
   phases[phase]=cats
  rows.append(phases)
 out[case]=rows
(ROOT/'docs/startup-faults-round2/phase-residency.json').write_text(json.dumps(out,indent=2)+'\n')
for case,rows in out.items():
 print(case)
 for phase in ['program native','runtime native','instantiate','top level']:
  if phase in rows[0]:print(phase,rows[0][phase])
