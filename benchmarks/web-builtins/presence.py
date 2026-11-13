#!/usr/bin/env python3
"""Warm page inclusion costs. Run inside a bounded systemd scope.
RssAnon uses /proc sampling (default 2 ms; --sample-interval overrides it).
Reported peaks are lower bounds.
"""
import argparse,json,os,pathlib,re,subprocess,time,statistics
p=argparse.ArgumentParser();p.add_argument('--baseline',required=True);p.add_argument('--candidate',default='target/test262/ferroscript');p.add_argument('--out',required=True);p.add_argument('--cpu',default='16');p.add_argument('--repeats',type=int,default=7);p.add_argument('--sample-interval',type=float,default=.002);a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
rows=[];sizes={}
for name,binary in [('baseline',a.baseline),('candidate',a.candidate)]:
 env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/name/'cache'))
 result=subprocess.run(['taskset','-c',a.cpu,str(pathlib.Path(binary).resolve()),'run','--tiered','/data/ferro-agents/shared-bench/page.js'],env=env,text=True,capture_output=True,timeout=900)
 (root/(name+'-warmup.log')).write_text(result.stdout+result.stderr)
 if result.returncode:raise RuntimeError(result.stderr)
 cache=root/name/'cache'/'runtimes'
 wasm=max(cache.glob('runtime-v*-script-*.wasm'),key=lambda f:f.stat().st_size)
 native=max(cache.glob('runtime-v*-script-*.cwasm'),key=lambda f:f.stat().st_size)
 sections=subprocess.check_output(['readelf','-SW',str(native)],text=True)
 size=int(re.search(r'\.text\s+PROGBITS\s+\S+\s+\S+\s+(\S+)',sections)[1],16)
 sizes[name]={'wasm_bytes':wasm.stat().st_size,'native_text_bytes':size}
for rep in range(a.repeats):
 for name,binary in [('baseline',a.baseline),('candidate',a.candidate)]:
  env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/name/'cache'))
  stat=root/f'{name}-{rep}.perf'
  with (root/f'{name}-{rep}.log').open('w') as log:
   process=subprocess.Popen(['taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u,page-faults,minor-faults,major-faults','-o',str(stat),str(pathlib.Path(binary).resolve()),'run','--tiered','/data/ferro-agents/shared-bench/page.js'],env=env,stdout=log,stderr=log)
   peak=0;child=None;deadline=time.monotonic()+120
   while process.poll() is None:
    if time.monotonic()>deadline:process.kill();raise TimeoutError()
    try:
     if child is None:
      children=pathlib.Path(f'/proc/{process.pid}/task/{process.pid}/children').read_text().split()
      if children:child=int(children[0])
     if child:
      status=pathlib.Path(f'/proc/{child}/status').read_text();m=re.search(r'^RssAnon:\s+(\d+)',status,re.M)
      if m:peak=max(peak,int(m[1]))
    except (FileNotFoundError,ProcessLookupError):pass
    time.sleep(a.sample_interval)
   if process.returncode:raise RuntimeError(f'{name} exited {process.returncode}')
  values={}
  for line in stat.read_text().splitlines():
   if line.startswith('#') or not line:continue
   cells=line.split(',');values[cells[2]]=int(cells[0])
  row={'engine':name,'repeat':rep,'counters':values,'peak_rssanon_kib_sampled':peak,'load':pathlib.Path('/proc/loadavg').read_text().strip()};rows.append(row);print(json.dumps(row),flush=True)
  (root/'results.json').write_text(json.dumps({'sample_interval_seconds':a.sample_interval,'sizes':sizes,'visits':rows},indent=2)+'\n')
print(json.dumps({'sizes':sizes,'medians':{name:{key:statistics.median([r['counters'][key] for r in rows if r['engine']==name]) for key in rows[0]['counters']} for name in sizes}},indent=2))
