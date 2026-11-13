#!/usr/bin/env python3
"""Warm-runtime frontend+Wasm-validation counts; compile never reuses a unit."""
import argparse,json,os,re,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',action='append',required=True,help='label=path');p.add_argument('--out',required=True);p.add_argument('--reps',type=int,default=3);p.add_argument('files',nargs='+');a=p.parse_args()
with open(a.out,'a',buffering=1) as out:
 for f in a.files:
  for rep in range(-1,a.reps):
   for binary in a.binary:
    label,path=binary.split('=',1);root=Path('target/native-ops/compile-cache')/label/Path(f).name;root.mkdir(parents=True,exist_ok=True);root.chmod(0o700)
    env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root.resolve()))
    stats=root/'stats.txt';log=root/'compile.log';wasm=root/'output.wasm'
    command=['timeout','360','taskset','-c','22','perf','stat','-x,','-e','instructions:u','-o',str(stats),'--',str(Path(path).resolve()),'compile','--link','runtime',f,'-o',str(wasm)]
    start=time.monotonic()
    with log.open('w') as errors:
     child=subprocess.Popen(command,env=env,stdout=subprocess.DEVNULL,stderr=errors)
     _,status,usage=os.wait4(child.pid,0);child.returncode=os.waitstatus_to_exitcode(status)
    text=stats.read_text() if stats.exists() else '';count=re.search(r'^(\d+),,instructions:u',text,re.M)
    row=dict(label=label,file=f,rep=rep,returncode=child.returncode,instructions=int(count[1]) if count else None,wasm_bytes=wasm.stat().st_size if wasm.exists() else None,wall_seconds=time.monotonic()-start,user_seconds=usage.ru_utime,system_seconds=usage.ru_stime,maxrss_kib=usage.ru_maxrss,load=Path('/proc/loadavg').read_text().strip())
    if child.returncode:row['error']=log.read_text()[-2000:]
    out.write(json.dumps(row)+'\n');print(json.dumps(row),flush=True)
    if child.returncode:raise SystemExit(child.returncode)
