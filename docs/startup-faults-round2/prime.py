#!/usr/bin/env python3
"""Deliberately evict/prime only this cohort's private cache records.
mincore aliases are never dereferenced, so cannot raise SIGBUS on truncation.
Source and executable are primed without evicting shared files.
"""
import os,ctypes,pathlib,json,sys
from measure import ROOT,P
lib=ctypes.CDLL(None,use_errno=True);lib.mmap.restype=ctypes.c_void_p
lib.mmap.argtypes=[ctypes.c_void_p,ctypes.c_size_t,ctypes.c_int,ctypes.c_int,ctypes.c_int,ctypes.c_longlong]
lib.munmap.argtypes=[ctypes.c_void_p,ctypes.c_size_t];lib.mincore.argtypes=[ctypes.c_void_p,ctypes.c_size_t,ctypes.c_void_p]
os.sched_setaffinity(0,{15});buf=bytearray(1<<20)
def pages(fd,n):
 if not n:return [0,0]
 ptr=lib.mmap(None,n,1,2,fd,0)
 if ptr==ctypes.c_void_p(-1).value:raise OSError(ctypes.get_errno(),'mmap')
 try:
  vec=(ctypes.c_ubyte*((n+4095)//4096))();assert lib.mincore(ptr,n,vec)==0
  return [sum(v&1 for v in vec),len(vec)]
 finally:lib.munmap(ptr,n)
def scan(path,evict):
 with path.open('rb',buffering=0)as f:
  n=os.fstat(f.fileno()).st_size;before=pages(f.fileno(),n)
  if evict:
   os.fsync(f.fileno());os.posix_fadvise(f.fileno(),0,0,os.POSIX_FADV_DONTNEED)
  dropped=pages(f.fileno(),n)
  while f.readinto(buf):pass
  after=pages(f.fileno(),n)
  return {'file':str(path.relative_to(ROOT))if path.is_relative_to(ROOT)else str(path),'bytes':n,'before_resident_total':before,'after_evict_resident_total':dropped,'after_prime_resident_total':after}
label=sys.argv[1];rows=[]
for d in sorted((ROOT/'target/startup-faults-round2/cache'/label).glob('*/runtimes')):
 rows.extend(scan(p,True)for p in sorted(d.iterdir())if p.is_file())
sources=set(P.values())
if (ROOT/'target/startup-faults-round2/cache'/label/'objects-native').exists():
 sources.update([ROOT.parent.parent/'shared-bench/wl/app-objects.long.js',ROOT.parent.parent/'shared-bench/wl/tooling-acorn.long.js'])
rows.extend(scan(p,False)for p in sources)
rows.append(scan(ROOT/(sys.argv[2]if len(sys.argv)>2 else'target/startup-faults-round2/bin/final5/baseline'),False))
path=ROOT/'target/startup-faults-round2'/label/'priming.json';path.parent.mkdir(exist_ok=True);path.write_text(json.dumps(rows,indent=2)+'\n')
assert all(r['after_prime_resident_total'][0]==r['after_prime_resident_total'][1]for r in rows)
print('primed',len(rows),'files',sum(r['bytes']for r in rows),'bytes',flush=True)
