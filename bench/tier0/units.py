#!/usr/bin/env python3
import os, pathlib, subprocess, json, statistics, re
import argparse
parser=argparse.ArgumentParser(description="Cold and changed-inline tiered script-unit replay; runtime/fixed engines cached.")
parser.add_argument('--probe',type=pathlib.Path,required=True)
parser.add_argument('--work',type=pathlib.Path,required=True)
parser.add_argument('--shim',default='/data/ferro-agents/bench/youtube/dom-shim.js')
parser.add_argument('--base',default='/data/ferro-agents/bench/youtube/base.js')
parser.add_argument('--cpu',default='10')
parser.add_argument('--repetitions',type=int,default=3)
parser.add_argument('--threshold',default='10000')
args=parser.parse_args()
root=args.work.resolve();root.mkdir(parents=True,exist_ok=True);(root/'tmp').mkdir(exist_ok=True)
probe=args.probe.resolve()
inputs=[args.shim,args.base]
rows=[]
for config in ['full','quick']:
 for repeat in range(args.repetitions):
  for mode in ['combined','independent']:
   for phase in ['cold','warm']:
    work=root/f'measure-{config}-{repeat}-{mode}-{phase}';work.mkdir(exist_ok=True)
    ctl,ack,perf=[work/name for name in ['ctl','ack','perf']]
    for path in [ctl,ack]:
     if path.exists():path.unlink()
     os.mkfifo(path)
    env=dict(os.environ,PROBE_CONFIG=config,PROBE_PHASE=phase,PROBE_PERF_CTL=str(ctl),PROBE_PERF_ACK=str(ack),FERROSCRIPT_TIER_THRESHOLD=args.threshold,FERROSCRIPT_COMPILER_THREADS='1',RAYON_NUM_THREADS='1',FERROSCRIPT_TIER_STATS='1',TMPDIR=str(root/'tmp'),FERROSCRIPT_CACHE_DIR=str(root/('measurement-cache-'+config)))
    with (work/'stdout').open('w') as out, (work/'stderr').open('w') as err:
     child=subprocess.Popen(['perf','stat','-D','-1','--control',f'fifo:{ctl},{ack}','-x,','-o',str(perf),'-e','instructions:u','--','taskset','-c',args.cpu,str(probe),mode,*inputs],stdout=out,stderr=err,env=env)
     _,status,usage=os.wait4(child.pid,0)
     child.returncode=os.waitstatus_to_exitcode(status)
    stdout=(work/'stdout').read_text();stderr=(work/'stderr').read_text()
    if child.returncode:raise RuntimeError(stderr[-5000:])
    sample=json.loads(stdout.splitlines()[-1]);sample.update(config=config,repeat=repeat,phase=phase,peak_rss_kib=usage.ru_maxrss,process_cpu_seconds=usage.ru_utime+usage.ru_stime)
    sample['instructions']=int(next(line for line in perf.read_text().splitlines() if 'instructions:u' in line).split(',')[0])
    counts=iter([(int(a),int(b),int(c)) for a,b,c in re.findall(r'ferroscript-tier0: (\d+) interpreted bodies, (\d+) header/bytecode bytes, (\d+) directory bytes',stderr)])
    for visit in sample['visits']:
     for unit in visit['units']:
      if not unit.get('hit',False):
       functions,bytecode,directory=next(counts)
       unit.update(interpreted_functions=functions,header_bytecode_bytes=bytecode,bytecode_directory_bytes=directory)
    rows.append(sample)
    (root/'measurements.json').write_text(json.dumps(rows,indent=2)+'\n')
    print(config,repeat,mode,phase,sample['instructions'],sample['visits'][0 if phase=='cold' else 1]['seconds'],flush=True)
summary={}
for config in ['full','quick']:
 for mode in ['combined','independent']:
  for phase in ['cold','warm']:
   samples=[r for r in rows if (r['config'],r['mode'],r['phase'])==(config,mode,phase)]
   i=0 if phase=='cold' else 1
   summary[f'{config}.{mode}.{phase}']={'instructions':statistics.median(r['instructions'] for r in samples),'seconds':statistics.median(r['visits'][i]['seconds'] for r in samples),'samples':samples}
(root/'measurement-summary.json').write_text(json.dumps(summary,indent=2)+'\n')
