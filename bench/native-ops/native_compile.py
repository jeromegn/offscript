#!/usr/bin/env python3
"""Cold unit versus warm execution, with a warm separately cached native runtime."""
import argparse,json,os,re,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',action='append',required=True,help='cache-label=path');p.add_argument('--out',required=True);p.add_argument('--reps',type=int,default=3);p.add_argument('files',nargs='+');a=p.parse_args()
with open(a.out,'a',buffering=1) as out:
 for f in a.files:
  for rep in range(-1,a.reps):
   for spec in (a.binary if rep%2 else a.binary[::-1]):
    label,binary=spec.split('=',1);cache=Path('target/native-ops/native-compile-cache')/label/Path(f).name;runtime=cache/'runtimes'
    if not runtime.exists():
     source=Path('target/generic-loop/cache')/label/'native'/Path(f).name/'runtimes';runtime.mkdir(parents=True);cache.chmod(0o700)
     subprocess.run(['cp','-a','--reflink=auto',str(source)+'/.',str(runtime)],check=True)
    for artifact in runtime.glob('unit*'):artifact.unlink()
    env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(cache.resolve()))
    for phase in ['cold','warm']:
     stat=cache/'perf.txt';log=cache/'run.log';stdout=cache/'stdout.txt'
     cmd=['timeout','360','taskset','-c','23','perf','stat','-x,','-e','instructions:u','-o',str(stat),'--',str(Path(binary).resolve()),'run',f]
     start=time.monotonic()
     with log.open('w') as errors,stdout.open('w') as output:
      child=subprocess.Popen(cmd,env=env,stdout=output,stderr=errors);_,status,usage=os.wait4(child.pid,0);child.returncode=os.waitstatus_to_exitcode(status)
     match=re.search(r'^(\d+),,instructions:u',stat.read_text(),re.M)
     row=dict(label=label,file=f,rep=rep,phase=phase,returncode=child.returncode,instructions=int(match[1]) if match else None,wall_seconds=time.monotonic()-start,user_seconds=usage.ru_utime,system_seconds=usage.ru_stime,maxrss_kib=usage.ru_maxrss,load=Path('/proc/loadavg').read_text().strip())
     if child.returncode:row['error']=log.read_text()[-2000:]
     out.write(json.dumps(row)+'\n');print(json.dumps(row),flush=True)
     if child.returncode:raise SystemExit(child.returncode)
