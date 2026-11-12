#!/usr/bin/env python3
"""Summarise paired N/0 perf runs and independent tier diagnostics."""
import json, pathlib, re, statistics, sys
root=pathlib.Path(sys.argv[1]); out={}
for mode in ('tiered','native','feedback','stats','counts'):
 p=root/f'{mode}.json'
 if not p.exists(): continue
 data=json.loads(p.read_text())
 if not data.get('uptime_end'): continue
 dest={'uptime_start':data['uptime_start'],'uptime_end':data.get('uptime_end'),'binaries':data['binaries'],'workloads':{}}
 for name in dict.fromkeys(r['name'] for r in data['runs']):
  row={}
  for label in ('before','after'):
   runs=[r for r in data['runs'] if r['name']==name and r['label']==label]
   if mode in ('stats','counts'):
    def events(run):
     result={}
     for line in pathlib.Path(run['log']).read_text().splitlines():
      if line.startswith('ferroscript-') and ': {' in line:
       key, val=line.split(': ',1)
       result.setdefault(key,[]).append(json.loads(val))
     return result
    cold=events(next(r for r in runs if r['tag']=='cold' and r['variant']=='n'))
    warm=events(next(r for r in runs if r['tag']=='0' and r['variant']=='n'))
    comp=cold.get('ferroscript-tier-up-compile',[])
    feedback=cold.get('ferroscript-call-feedback',[])
    row[label]={'warm_counts':warm.get('ferroscript-direct-call-counts',[]),'cold_counts':cold.get('ferroscript-direct-call-counts',[]),
      'text':sum(e['text'] for e in comp),'wasm':sum(e['wasm'] for e in comp),'frontend_ms':sum(e['frontend_ms'] for e in comp),
      'native_ms':sum(e['native_ms'] for e in comp),'mono_sites':sum(e['sites'] for e in feedback),'outside_batch':sum(e['outside_batch'] for e in feedback),
      'cold_specialised':sum(e['specialised'] for e in cold.get('ferroscript-direct-calls',[])),'cold_events':cold,'warm_events':warm}
   else:
    samples={k:[] for k in ('instructions','cycles')}
    for rep in sorted(set(r['tag'] for r in runs if r['tag'].isdigit())):
     pair={r['variant']:r for r in runs if r['tag']==rep}
     for key in samples: samples[key].append(pair['n'][key]-pair['0'][key])
    row[label]={k:{'samples':v,'min':min(v),'median':statistics.median(v)} for k,v in samples.items()}
  if mode not in ('stats','counts'):
   row['removed_percent']={k:100*(1-row['after'][k]['median']/row['before'][k]['median']) for k in ('instructions','cycles')}
  dest['workloads'][name]=row
 out[mode]=dest
path=pathlib.Path(sys.argv[2]) if len(sys.argv)>2 else root/'summary.json'
path.write_text(json.dumps(out,indent=2)+'\n')
for mode,data in out.items():
 print(mode, data['uptime_start'],data['uptime_end'])
 for name,row in data['workloads'].items():
  print(name,row.get('removed_percent') or {k:row[k]['warm_counts'] for k in ['before','after']})
