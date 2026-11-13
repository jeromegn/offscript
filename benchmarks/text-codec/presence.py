#!/usr/bin/env python3
"""Alternate warm page visits; run inside an 8 GiB systemd scope."""
import argparse,json,os,pathlib,re,subprocess,time
p=argparse.ArgumentParser();p.add_argument('--baseline',required=True);p.add_argument('--candidate',default='target/test262/ferroscript');p.add_argument('--page',default='/data/ferro-agents/shared-bench/page.js');p.add_argument('--out',default='target/text-codec/presence-final');p.add_argument('--cpu',default='16');p.add_argument('--repeats',type=int,default=3);a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
rows=[];sizes={}
for name,binary in [('baseline',a.baseline),('candidate',a.candidate)]:
 environment=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/name/'cache'),FERROSCRIPT_LOAD_TIMINGS='1')
 result=subprocess.run(['taskset','-c',a.cpu,str(pathlib.Path(binary).resolve()),'run','--tiered',a.page],env=environment,text=True,capture_output=True,timeout=900)
 (root/(name+'-warmup.log')).write_text(result.stdout+result.stderr)
 if result.returncode:raise RuntimeError(result.stderr)
 cache=root/name/'cache'/'runtimes'
 wasm=max(cache.glob('runtime-v*-script-*.wasm'),key=lambda f:f.stat().st_size)
 native=max(cache.glob('runtime-v*-script-*.cwasm'),key=lambda f:f.stat().st_size)
 sections=subprocess.check_output(['readelf','-SW',str(native)],text=True)
 size=int(re.search(r'\.text\s+PROGBITS\s+\S+\s+\S+\s+(\S+)',sections)[1],16)
 sizes[name]={'wasm_bytes':wasm.stat().st_size,'native_text_bytes':size,'runtime_wasm':str(wasm),'runtime_native':str(native)}
for rep in range(a.repeats):
 for name,binary in [('baseline',a.baseline),('candidate',a.candidate)]:
  environment={k:v for k,v in os.environ.items() if k not in ['FERROSCRIPT_LOAD_TIMINGS','FERROSCRIPT_LOAD_CPU','FERROSCRIPT_TIMINGS']};environment['FERROSCRIPT_CACHE_DIR']=str(root/name/'cache')
  stat=root/f'{name}-{rep}.perf';start=time.monotonic_ns()
  result=subprocess.run(['taskset','-c',a.cpu,'perf','stat','-x,','-e','instructions:u,page-faults,minor-faults,major-faults','-o',str(stat),str(pathlib.Path(binary).resolve()),'run','--tiered',a.page],env=environment,text=True,capture_output=True,timeout=120)
  if result.returncode:raise RuntimeError(result.stdout+result.stderr)
  values={}
  for line in stat.read_text().splitlines():
   if line.startswith('#') or not line:continue
   cells=line.split(',');values[cells[2]]=int(cells[0])
  row={'engine':name,'repeat':rep,'wall_ns':time.monotonic_ns()-start,'counters':values,'load':pathlib.Path('/proc/loadavg').read_text().strip()};rows.append(row);print(json.dumps(row),flush=True)
  (root/'results.json').write_text(json.dumps({'sizes':sizes,'visits':rows},indent=2)+'\n')
