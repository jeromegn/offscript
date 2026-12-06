"""Archived driver; PAGE_PROBE_ROOT selects the original output directory (verified/ for memory)."""
import pathlib,subprocess,os,json
R=pathlib.Path(os.environ.get("PAGE_PROBE_ROOT", str(pathlib.Path(__file__).resolve().parent))).resolve()
B=R.parent/'direct-calls-round2/checked/bin'
configs={'base':('baseline',{}),'current':('after',{}),'off':('after',{'OFFSCRIPT_DIRECT_CALLS':'0'}),'dormant':('after',{'OFFSCRIPT_TIER_THRESHOLD':'inf'}),'full':('after',{'OFFSCRIPT_DIRECT_CALL_FULL':'1'}),'base-inf':('baseline',{'OFFSCRIPT_TIER_THRESHOLD':'inf'}),'high':('after',{'OFFSCRIPT_TIER_THRESHOLD':'1000000'}),'previous':('previous',{})}
rows=[]
for name,(binary,extra) in configs.items():
 cache=R/'cache'/name;cache.mkdir(mode=0o700,exist_ok=True)
 env=os.environ.copy();env.update(OFFSCRIPT_CACHE_DIR=str(cache),OFFSCRIPT_TIER_DETERMINISTIC='1',OFFSCRIPT_TIER_SETTLE_MS='1000');env.update(extra)
 cmd=['taskset','-c','14',str(B/binary),'run','--tiered','/data/ferro-agents/shared-bench/page.js']
 scope=['systemd-run','--user','--scope','-q','-p','MemoryMax=8G','-p','MemorySwapMax=0','--','timeout','240']
 for rep in range(4):
  csv=R/'logs'/f'{name}-{rep}.csv'
  with (R/'logs'/f'{name}-{rep}.log').open('w') as f:
   p=subprocess.run(scope+['perf','stat','-x,','-e','instructions:u,cycles:u,minor-faults,major-faults','-o',str(csv),'--']+cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
  rows.append(dict(name=name,rep=rep,rc=p.returncode,csv=csv.read_text())); print(name,rep,p.returncode,csv.read_text().splitlines()[2:4],flush=True)
 env.update(OFFSCRIPT_LOAD_CPU='1',OFFSCRIPT_TIER_STATS='1',OFFSCRIPT_LAZY_TIMINGS='1')
 with (R/'logs'/f'{name}-phases.log').open('w') as f:subprocess.run(scope+cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
 if name in ['base','current']:
  env.update(OFFSCRIPT_PERF_MAP='1')
  with (R/'logs'/f'{name}-record.log').open('w') as f:subprocess.run(scope+['perf','record','-e','instructions:u','-c','20011','-o',str(R/f'{name}.data'),'--']+cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
  with (R/'logs'/f'{name}-threads.log').open('w') as f:subprocess.run(scope+['perf','stat','--per-thread','-e','instructions:u','--']+cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
(R/'switches.json').write_text(json.dumps(rows,indent=2))
