#!/usr/bin/env python3
"""Record parser floors and oxc scope/placeholder-emission instruction counts."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import subprocess

spec=importlib.util.spec_from_file_location('tier0_measure',Path(__file__).with_name('measure.py'))
measure=importlib.util.module_from_spec(spec); spec.loader.exec_module(measure)
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--probe',type=Path,required=True)
p.add_argument('--oxc',type=Path,required=True)
p.add_argument('--cpu',default='13')
p.add_argument('--repetitions',type=int,default=3)
p.add_argument('--output',type=Path,required=True)
p.add_argument('sources',nargs='+',type=Path)
a=p.parse_args()
rows={}
for parser,phase in [('oxc','parse'),('oxc','scope'),('oxc','emit'),('tsrs','parse'),('oxc-parser','parse')]:
    command = [a.oxc.resolve()] if parser=='oxc-parser' else [a.probe.resolve(),parser]
    command+=a.sources
    env=dict(os.environ,TIER0_PHASE=phase)
    counts=measure.count(command,env,a.cpu,a.repetitions)
    times=[]
    for _ in range(a.repetitions):
        run=subprocess.run(['taskset','-c',a.cpu,*map(str,command)],env=env,capture_output=True,text=True,check=True)
        times.append(json.loads(run.stdout))
    rows[f'{parser}-{phase}']={'instructions':counts,'runs':times}
    print(parser,phase,counts,flush=True)
    a.output.write_text(json.dumps({'cpu':a.cpu,'sources':list(map(str,a.sources)),'rows':rows},indent=2)+'\n')
