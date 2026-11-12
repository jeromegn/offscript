"""Archived driver; PAGE_PROBE_ROOT selects the original output directory (verified/ for memory)."""
import subprocess,os,pathlib,time,signal
R=pathlib.Path(os.environ.get("PAGE_PROBE_ROOT", str(pathlib.Path(__file__).resolve().parent))).resolve()
for name,b in [('fixed','fixed')]:
 pidfile=R/'logs'/f'{name}-stop.pid';pidfile.unlink(missing_ok=True)
 env=os.environ.copy();env.update(FERROSCRIPT_CACHE_DIR=next(r['cache'] for r in __import__('json').load(open(R/'final/page-baseline-before-after.json'))['runs'] if r['label']=='after'),FERROSCRIPT_TIER_DETERMINISTIC='1',LD_PRELOAD=str(R/'phases.so'),PHASE_GUEST_STOP=str(pidfile))
 with (R/'logs'/f'{name}-attach-output.log').open('w') as f:
  p=subprocess.Popen(['timeout','30','taskset','-c','14',str(R/'final/bin/after'),'run','--tiered','/data/ferro-agents/shared-bench/page.js'],env=env,stdout=f,stderr=subprocess.STDOUT)
  try:
   end=time.monotonic()+5
   while not pidfile.exists() and time.monotonic()<end:time.sleep(.001)
   pid=int(pidfile.read_text());tids=','.join(x.name for x in pathlib.Path(f'/proc/{pid}/task').iterdir())
   q=subprocess.Popen(['perf','stat','--per-thread','-t',tids,'-e','instructions:u','--timeout','5000','-o',str(R/'logs'/f'{name}-per-thread.log')])
   time.sleep(.1);os.kill(pid,signal.SIGCONT)
   assert p.wait(timeout=10)==0;assert q.wait(timeout=10)==0
  finally:
   if p.poll() is None:
    if "pid" in locals():
     try:os.kill(pid,signal.SIGKILL)
     except ProcessLookupError:pass
    p.kill();p.wait()
