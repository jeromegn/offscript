import os,sys,pathlib,subprocess,time,json,re,hashlib,statistics
R=pathlib.Path(sys.argv[3]).resolve() if len(sys.argv)>3 else pathlib.Path.cwd()/'target/realm-memory/reproduce';R.mkdir(parents=True,exist_ok=True)
B={'reference':pathlib.Path(sys.argv[1]).resolve(),'candidate':pathlib.Path(sys.argv[2]).resolve()}
W=['raytrace','richards','navier-stokes']; records=[]
def run(cmd,env,log):
 with log.open('w') as f:
  p=subprocess.Popen(cmd,env=env,stdout=f,stderr=subprocess.STDOUT);(R/'active-pid').write_text(str(p.pid));code=p.wait()
 if code:raise RuntimeError((cmd,code,log.read_text()[-1000:]))
def parse_fields(s):
 return {m[1]:int(m[2]) for l in s.splitlines() if (m:=re.match(r'^(\w+):\s+(\d+) kB',l))}
def smaps(pid):
 s=pathlib.Path(f'/proc/{pid}/smaps').read_text();rows=[]
 for l in s.splitlines():
  m=re.match(r'^([0-9a-f]+)-([0-9a-f]+)\s+(\S+)\s+([0-9a-f]+)\s+\S+\s+\d+\s*(.*)',l)
  if m:rows.append({'start':int(m[1],16),'end':int(m[2],16),'perms':m[3],'offset':int(m[4],16),'path':m[5]})
  elif rows and (m:=re.match(r'^(\w+):\s+(\d+) kB',l)):rows[-1][m[1]]=int(m[2])
 return rows
base={k:v for k,v in os.environ.items() if k not in ['LD_PRELOAD','MALLOC_CONF','_RJEM_MALLOC_CONF','FERROSCRIPT_TIMINGS','FERROSCRIPT_LOAD_TIMINGS','FERROSCRIPT_GC_LOG']}
envs={k:{**base,'FERROSCRIPT_CACHE_DIR':str(R/('cache-'+k))} for k in B}
for w in W:
 s=(pathlib.Path('vendor/javascript-zoo/bench')/(w+'.js')).read_text()
 for held in (False,True):
  stem=w+('-held' if held else '')
  src=R/(stem+'.js');src.write_text(s+("\nprint('MEMORY_HOLD_BEGIN');Atomics.wait(new Int32Array(new SharedArrayBuffer(4)),0,0,2500);print('MEMORY_HOLD_END');\n" if held else ''))
  for k,b in B.items():
   wasm=R/(stem+'-'+k+'.wasm')
   run([str(b),'compile',str(src),'-o',str(wasm)],envs[k],R/(stem+'-'+k+'-compile.log'))
   run([str(b),'run',str(wasm),'--gc-heap-mib','8'],envs[k],R/(stem+'-'+k+'-warm.log'))
print('compiled and native caches warmed',flush=True)
import ctypes
libc=ctypes.CDLL(None,use_errno=True)
libc.mmap.argtypes=[ctypes.c_void_p,ctypes.c_size_t,ctypes.c_int,ctypes.c_int,ctypes.c_int,ctypes.c_long]
libc.mmap.restype=ctypes.c_void_p
libc.mincore.argtypes=[ctypes.c_void_p,ctypes.c_size_t,ctypes.c_void_p]
libc.munmap.argtypes=[ctypes.c_void_p,ctypes.c_size_t]
def cached(f):
 n=f.stat().st_size
 if not n:return {'path':str(f),'bytes':0,'pages':0,'cached_pages':0}
 fd=os.open(f,os.O_RDONLY);ptr=libc.mmap(None,n,0,2,fd,0);os.close(fd)
 if ptr==ctypes.c_void_p(-1).value:raise OSError(ctypes.get_errno(),'mmap mincore')
 v=(ctypes.c_ubyte*((n+4095)//4096))()
 try:
  if libc.mincore(ptr,n,v):raise OSError(ctypes.get_errno(),'mincore')
  return {'path':str(f),'bytes':n,'pages':len(v),'cached_pages':sum(bool(x&1) for x in v)}
 finally:libc.munmap(ptr,n)
def prime():
 files=list(B.values())+[p for k in B for p in (R/('cache-'+k)).rglob('*') if p.is_file()]+list(R.glob('*.wasm'))
 for f in files:
  with f.open('rb',buffering=0) as x:
   while x.read(1<<20):pass
 return [cached(f) for f in files]
for rep in range(3):
 for w in W:
  for held in (False,True):
   stem=w+('-held' if held else '')
   for k in (list(B) if rep%2==0 else list(reversed(B))):
    n=prime();label=f'{stem}-{k}-{rep}';env=envs[k].copy()
    if held:env.update(FERROSCRIPT_TIMINGS='1',FERROSCRIPT_LOAD_TIMINGS='1',FERROSCRIPT_FAULT_RANGES='1',FERROSCRIPT_GC_LOG='1')
    start=time.monotonic();samples=[];peaks={};best={};lastmap=0
    with (R/(label+'.out')).open('w') as out,(R/(label+'.err')).open('w') as err:
     cmd=['taskset','-c','2',str(B[k]),'run',str(R/(stem+'-'+k+'.wasm')),'--gc-heap-mib','8']
     p=subprocess.Popen(cmd,env=env,stdout=out,stderr=err);(R/'active-pid').write_text(str(p.pid))
     while p.poll() is None:
      try:
       f=parse_fields(pathlib.Path(f'/proc/{p.pid}/status').read_text());row={'t':time.monotonic()-start,**{a:f.get(a,0) for a in ['VmRSS','VmHWM','RssAnon','RssFile','RssShmem']}}
       samples.append(row)
       # Capture mappings and rollup near each newly observed status peak.
       kinds=[a for a in ['VmRSS','RssAnon','RssFile'] if row[a]>best.get(a,-1)]
       if kinds:
        roll=parse_fields(pathlib.Path(f'/proc/{p.pid}/smaps_rollup').read_text());maps=smaps(p.pid)
        if maps and parse_fields(pathlib.Path(f'/proc/{p.pid}/status').read_text()).get('VmRSS',0):
         for a in kinds:best[a]=row[a];peaks[a]={'status':row,'rollup':roll,'mappings':maps}
       if held and time.monotonic()-lastmap>.08:
        lastmap=time.monotonic();rp=parse_fields(pathlib.Path(f'/proc/{p.pid}/smaps_rollup').read_text());mp=smaps(p.pid)
        if mp and parse_fields(pathlib.Path(f'/proc/{p.pid}/status').read_text()).get('VmRSS',0):settled={'status':row,'rollup':rp,'mappings':mp}
      except (FileNotFoundError,ProcessLookupError,PermissionError):pass
      time.sleep(.001)
     code=p.wait()
    if code:raise RuntimeError((label,code,(R/(label+'.err')).read_text()[-1000:]))
    rec={'label':label,'binary':k,'workload':w,'held':held,'rep':rep,'pid':p.pid,'page_cache':'both executables, all private cache files and inputs read to EOF immediately before launch','primed_files':len(n),'page_cache_mincore':n,'command':cmd,'peaks':peaks,'samples':samples,'elapsed':time.monotonic()-start}
    if held:rec['settled']=settled
    records.append(rec);(R/'measurements.json').write_text(json.dumps({'binaries':{a:{'path':str(b),'sha256':hashlib.sha256(b.read_bytes()).hexdigest()} for a,b in B.items()},'records':records},indent=2)+'\n')
    print(label,best,'seconds',round(rec['elapsed'],2),flush=True)
(R/'active-pid').unlink()
