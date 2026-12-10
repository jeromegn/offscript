#!/usr/bin/env python3
"""Standalone footprint comparison; generated programs/artifacts stay in target/."""
import argparse
import importlib.util
import json
from pathlib import Path
import time

ROOT = Path(__file__).resolve().parents[3]
spec = importlib.util.spec_from_file_location('gate', ROOT / 'scripts/perf-gate.py')
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)
p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--before', type=Path, required=True)
p.add_argument('--main', type=Path, required=True)
p.add_argument('--fixed', type=Path, required=True)
p.add_argument('--output', type=Path, required=True)
p.add_argument('--cpus', default='4,5')
a = p.parse_args()
work = ROOT / 'target/standalone-size/measurement'
work.mkdir(parents=True, exist_ok=True)
programs = {'minimal': 'print(1);\n'}
# Execute the lazy getter while retaining a single row. typeof is an observable
# public reference; it deliberately does not invoke transport or schedule work.
for group, name in [('codecs','TextEncoder'),('exceptions','DOMException'),('base64','atob'),
 ('events','Event'),('abort','AbortController'),('clone','structuredClone'),('url','URL'),
 ('pattern','URLPattern'),('streams','ReadableStream'),('text-streams','TextEncoderStream'),
 ('console','console'),('global-events','self'),('timers','setTimeout'),
 ('performance','performance'),('navigator','navigator'),('messaging','MessageChannel'),
 ('compression','CompressionStream'),('headers','Headers'),('blob','Blob'),('form-data','FormData'),('fetch','fetch')]:
    programs['used-'+group] = f'print(typeof {name});\n'
paths = {}
for name, source in programs.items():
    path = work / (name+'.js'); path.write_text(source); paths[name] = path
for name in ['raytrace','richards','navier-stokes','deltablue','splay','crypto']:
    paths['zoo-'+name] = ROOT / f'vendor/javascript-zoo/bench/{name}.js'
for name in ['zoo-richards','app-objects']:
    paths[name+'-setup'] = Path('/data/ferro-agents/shared-bench/wl') / (name+'.0.js')
result = {'programs':{}, 'binaries':{}}
for label, binary in [('0b99f196',a.before),('de890303',a.main),('fixed',a.fixed)]:
    binary = binary.resolve(); result['binaries'][label] = {'path':str(binary),'sha256':gate.sha(binary)}
    for name, path in paths.items():
        start=time.monotonic()
        cpu, instructions, size, faults, rss = gate.compile_program(binary,path,work/(name+'-'+label+'.wasm'),a.cpus,180)
        value={'bytes':size,'compile_cpu_s':cpu,'compile_wall_s':time.monotonic()-start,
               'compile_instructions':instructions,'compile_page_faults':faults,'compile_peak_rss_kib':rss,
               'source_sha256':gate.sha(path)}
        result['programs'].setdefault(name,{})[label]=value
        print(label,name,size,flush=True)
    a.output.write_text(json.dumps(result,indent=2)+'\n')
