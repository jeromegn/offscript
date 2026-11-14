#!/usr/bin/env python3
"""Deliberately evict/prime private copies, not shared host caches.
Engine artifacts remain valid. This is cold file data, not cold compilation.
"""
import ctypes,json,mmap,os,pathlib,random,shutil,time
from measure import ROOT,PROGRAMS,spawn
os.sched_setaffinity(0,{15});out=ROOT/'target/startup-lazy/cold';out.mkdir(parents=True,exist_ok=True)
libc=ctypes.CDLL(None,use_errno=True)
libc.mincore.argtypes=[ctypes.c_void_p,ctypes.c_size_t,ctypes.c_void_p]
def resident(files):
 total=present=0
 for p in files:
  if not p.stat().st_size:continue
  with p.open('rb') as f:
   with mmap.mmap(f.fileno(),0,access=mmap.ACCESS_COPY) as view:
    n=(len(view)+4095)//4096;vec=(ctypes.c_ubyte*n)();address=ctypes.addressof(ctypes.c_char.from_buffer(view))
    if libc.mincore(address,len(view),vec):raise OSError(ctypes.get_errno())
    total+=n;present+=sum(b&1 for b in vec)
 return {'resident_pages':present,'pages':total}
def evict(files):
 for p in files:
  with p.open('rb') as f:
   os.fdatasync(f.fileno());os.posix_fadvise(f.fileno(),0,0,os.POSIX_FADV_DONTNEED)
def prime(files):
 for p in files:
  with p.open('rb') as f:
   while f.read(256<<10):pass
x={'load_start':os.getloadavg(),'cpu':3,'rows':{}}
for name in ['empty','page']:
 for mode in ['tiered','native']:
  key=name+'-'+mode;cache=out/key;cache.mkdir(mode=0o700,exist_ok=True);runtimes=cache/'runtimes'
  if not runtimes.exists():
   shutil.copytree(ROOT/'target/startup-lazy/cache/baseline'/key/'runtimes',runtimes)
  source=cache/(name+'.js');shutil.copy2(PROGRAMS[name],source)
  files=list(runtimes.iterdir())+[source];env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache)}
  cmd=[str(ROOT/'target/startup-lazy/bin/baseline'),'run',*(['--tiered'] if mode=='tiered' else []),str(source)]
  discarded=spawn(cmd,env,3);assert discarded['exit']==0
  rows=[]
  for i in range(9):
   for cold in ([True,False] if i%2==0 else [False,True]):
    (evict if cold else prime)(files);before=resident(files);r=spawn(cmd,env,3);assert r['exit']==0
    rows.append({'cold':cold,'residency_before':before,**r})
  x['rows'][key]={'file_bytes':sum(p.stat().st_size for p in files),'rows':rows};x['load_end']=os.getloadavg();(out/'receipt.json').write_text(json.dumps(x,indent=2));print(key,os.getloadavg(),flush=True)
