#!/usr/bin/env python3
"""Alternating warm empty-script startup; perf measures guest process wall time.
Run under the same bounded systemd scope as presence.py, after other tests.
"""
import argparse, json, os, pathlib, subprocess, statistics, re
p=argparse.ArgumentParser()
p.add_argument('--baseline', required=True)
p.add_argument('--candidate', default='target/test262/ferroscript')
p.add_argument('--out', default='target/web-platform/empty')
p.add_argument('--cpu', default='16')
p.add_argument('--repeats', type=int, default=7)
a=p.parse_args();root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
script=root/'empty.js';script.write_text('')
rows=[]
for mode in ['native','tiered']:
    for name,binary in [('baseline',a.baseline),('candidate',a.candidate)]:
        env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/name/'cache'))
        command=[str(pathlib.Path(binary).resolve()),'run']+(['--tiered'] if mode=='tiered' else [])+[str(script)]
        subprocess.run(['taskset','-c',a.cpu,*command],env=env,check=True,timeout=300,capture_output=True)
    for rep in range(a.repeats):
        for name,binary in [('baseline',a.baseline),('candidate',a.candidate)]:
            env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/name/'cache'))
            command=[str(pathlib.Path(binary).resolve()),'run']+(['--tiered'] if mode=='tiered' else [])+[str(script)]
            stat=root/f'{mode}-{name}-{rep}.perf'
            result=subprocess.run(['taskset','-c',a.cpu,'perf','stat','--no-big-num','-e','instructions:u,page-faults','-o',str(stat),*command],env=env,capture_output=True,text=True,timeout=120,check=True)
            report=stat.read_text()
            values={key:int(re.search(r'^\s*(\d+)\s+'+re.escape(key)+r'\b',report,re.M)[1]) for key in ['instructions:u','page-faults']}
            values['seconds time elapsed']=float(re.search(r'([0-9.]+) seconds time elapsed',report)[1])
            row=dict(mode=mode,engine=name,repeat=rep,counters=values,load=pathlib.Path('/proc/loadavg').read_text().strip())
            rows.append(row);print(json.dumps(row),flush=True)
summary={mode:{name:{key:statistics.median(r['counters'][key] for r in rows if r['mode']==mode and r['engine']==name) for key in rows[0]['counters']} for name in ['baseline','candidate']} for mode in ['native','tiered']}
(root/'results.json').write_text(json.dumps(dict(visits=rows,medians=summary),indent=2)+'\n')
print(json.dumps(summary,indent=2))
