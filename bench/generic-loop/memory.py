#!/usr/bin/env python3
"""Per-process warm CLI peak RSS (includes loading; excludes fresh compilation)."""
import argparse,json,os,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',required=True);p.add_argument('--label',required=True);p.add_argument('--reps',type=int,default=3);p.add_argument('files',nargs='+');a=p.parse_args()
for f in a.files:
 cache=Path('target/generic-loop/cache')/a.label/'native'/Path(f).name
 if not cache.exists():raise RuntimeError('populate the private cache before measuring RSS')
 env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(cache.resolve()))
 for rep in range(a.reps):
  child=subprocess.Popen(['timeout','180','taskset','-c','22',str(Path(a.binary).resolve()),'run',f],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
  _,status,usage=os.wait4(child.pid,0);child.returncode=os.waitstatus_to_exitcode(status)
  print(json.dumps(dict(label=a.label,file=f,rep=rep,returncode=child.returncode,maxrss_kib=usage.ru_maxrss,load=Path('/proc/loadavg').read_text().strip())),flush=True)
