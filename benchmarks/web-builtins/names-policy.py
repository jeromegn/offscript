#!/usr/bin/env python3
"""Compare standalone policies; generated programs and Wasm stay under target/."""
import argparse
import importlib.util
import json
from pathlib import Path
import statistics
import time

ROOT=Path(__file__).resolve().parents[2]
spec=importlib.util.spec_from_file_location('gate',ROOT/'scripts/perf-gate.py')
gate=importlib.util.module_from_spec(spec);spec.loader.exec_module(gate)
p=argparse.ArgumentParser(description=__doc__)
for arg in ['before','main','conservative','names']:
    p.add_argument('--'+arg,type=Path,required=True)
p.add_argument('--output',type=Path,required=True)
p.add_argument('--cpus',default='4,5')
p.add_argument('--repetitions',type=int,default=3)
a=p.parse_args()
work=ROOT/'target/web-names/measurement';work.mkdir(parents=True,exist_ok=True)
minimal=work/'minimal.js';minimal.write_text('print(1);\n')
programs={'minimal':minimal}
for name in ['zoo-richards','app-objects']:
    programs[name+'-setup']=Path('/data/ferro-agents/shared-bench/wl')/(name+'.0.js')
for name in ['raytrace','richards','navier-stokes','deltablue','splay','crypto']:
    programs['zoo-'+name]=ROOT/f'vendor/javascript-zoo/bench/{name}.js'
executables={key:getattr(a,key).resolve() for key in ['before','main','conservative','names']}
result={'binaries':{k:{'sha256':gate.sha(v),'path':str(v)} for k,v in executables.items()},'cpus':a.cpus,'repetitions':a.repetitions,'programs':{}}
for name,source in programs.items():
    entry={'source_sha256':gate.sha(source),'samples':{k:[] for k in executables}}
    for iteration in range(a.repetitions):
        for label,binary in executables.items():
            start=time.monotonic()
            cpu,instructions,size,faults,rss=gate.compile_program(binary,source,work/(name+'-'+label+'.wasm'),a.cpus,180)
            entry['samples'][label].append({'bytes':size,'cpu_s':cpu,'wall_s':time.monotonic()-start,'instructions':instructions,'page_faults':faults,'peak_rss_kib':rss})
    entry['median']={k:{field:statistics.median(s[field] for s in samples) for field in samples[0]} for k,samples in entry['samples'].items()}
    result['programs'][name]=entry
    a.output.write_text(json.dumps(result,indent=2)+'\n')
    print(name, {k:v['bytes'] for k,v in entry['median'].items()},flush=True)
