"""Archived driver; PAGE_PROBE_ROOT selects the original output directory (verified/ for memory)."""
import pathlib,subprocess,time,os,json,re
R=pathlib.Path(os.environ.get("PAGE_PROBE_ROOT", str(pathlib.Path(__file__).resolve().parent))).resolve()
info=json.loads((R/'page-baseline-before-after.json').read_text());rows=[]
for rep in range(9):
 labels=['baseline','before','after'];labels=labels[rep%3:]+labels[:rep%3]
 for name in labels:
  cache=next(r['cache'] for r in info['runs'] if r['label']==name)
  pidfile=R/'logs'/f'anon-{name}.pid';pidfile.unlink(missing_ok=True)
  env=os.environ.copy();env.update(FERROSCRIPT_CACHE_DIR=cache,FERROSCRIPT_TIER_DETERMINISTIC='1',FERROSCRIPT_TIER_SETTLE_MS='1000')
  csv=R/'logs'/f'faults-{name}-{rep}.csv';log=csv.with_suffix('.log')
  cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=8G','-p','MemorySwapMax=0','--','timeout','60','perf','stat','-x,','-e','minor-faults,major-faults','-o',str(csv),'--','taskset','-c','14','env','LD_PRELOAD='+str(R.parent/'peak.so'),'ANON_PID_LOG='+str(pidfile),str(R/'bin'/name),'run','--tiered','/data/ferro-agents/shared-bench/page.js']
  peak=0;sample=0;pid=None;times=[]
  with log.open('w') as f:
   p=subprocess.Popen(cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
   while p.poll() is None:
    if pid is None and pidfile.exists():
     try:pid=int(pidfile.read_text())
     except ValueError:pass
    if pid:
     try:
      text=pathlib.Path(f'/proc/{pid}/status').read_text();m=re.search(r'^RssAnon:\s+(\d+)',text,re.M)
      if m:peak=max(peak,int(m[1]));sample+=1;times.append(time.monotonic_ns())
     except FileNotFoundError:pass
    time.sleep(.0002)
  assert p.returncode==0 and peak>0,(name,p.returncode,peak)
  row=dict(label=name,rep=rep,peak_RssAnon_kib=peak,samples=sample,max_sample_gap_us=max((b-a for a,b in zip(times,times[1:])),default=0)/1000)
  for line in csv.read_text().splitlines():
   z=line.split(',')
   if len(z)>2 and z[2].split(':')[0] in ['minor-faults','major-faults']:row[z[2].split(':')[0]]=int(z[0])
  rows.append(row);(R/'memory.json').write_text(json.dumps(rows,indent=2));print(row,flush=True)
