import json,pathlib,statistics,collections,sys,re,hashlib,subprocess
R=pathlib.Path(sys.argv[1] if len(sys.argv)>1 else __file__).resolve();R=R if R.is_dir() else R.parent
out={'code_commit':'848619ba','baseline_commit':'453d7219','previous_commit':'0960872e','modes':{}}
old=json.loads(pathlib.Path('docs/direct-calls/results.json').read_text());out['study_estimate']=old['study_estimate']
for mode,labels in [('tiered','baseline-previous-after'),('native','baseline-previous-after'),('feedback','baseline-previous-after-off'),('page','baseline-previous-after'),('stats','baseline-previous-after'),('counts','previous-after'),('profile','full-after')]:
 p=R/f'{mode}-{labels}.json'
 if not p.exists():continue
 d=json.loads(p.read_text())
 if not d.get('uptime_end'):continue
 dest={'uptime_start':d['uptime_start'],'uptime_end':d['uptime_end'],'binaries':d['binaries'],'workloads':{}};out['modes'][mode]=dest
 for name in dict.fromkeys(a['name'] for a in d['runs']):
  row={};dest['workloads'][name]=row
  for label in d['binaries']:
   runs=[a for a in d['runs'] if a['name']==name and a['label']==label]
   if mode in ['tiered','native','feedback','page']:
    values=collections.defaultdict(list)
    for tag in sorted(set(a['tag'] for a in runs if a['tag'].isdigit())):
     pair={a['variant']:a for a in runs if a['tag']==tag}
     if 'n' not in pair or (mode!='page' and '0' not in pair):continue
     for event in ['instructions','cycles']:values[event].append(pair['n'][event]-(0 if mode=='page' else pair['0'][event]))
    row[label]={e:{'samples':s,'min':min(s),'median':statistics.median(s)} for e,s in values.items()}
   elif mode=='stats':
    samples=[]
    for run in runs:
     if not run['tag'].isdigit():continue
     ev=run['events'].get('ferroscript-tier-up-compile',[])
     samples.append(dict(tag=run['tag'],text=sum(x['text'] for x in ev),wasm=sum(x['wasm'] for x in ev),frontend_ms=sum(x['frontend_ms'] for x in ev),native_ms=sum(x['native_ms'] for x in ev),functions=sum(x['functions'] for x in ev),batches=len(ev),query_ms=sum(x['cpu_ms'] for x in run['events'].get('ferroscript-call-entry-snapshot',[])),query_calls=sum(x['queries'] for x in run['events'].get('ferroscript-call-entry-snapshot',[])),query_failures=sum(x['failures'] for x in run['events'].get('ferroscript-call-entry-snapshot',[]))))
    row[label]={'samples':samples,**{k:{'min':min(x[k] for x in samples),'median':statistics.median(x[k] for x in samples)} for k in ['text','wasm','frontend_ms','native_ms','functions','batches','query_ms','query_calls','query_failures']}}
    s=[x['frontend_ms']+x['native_ms']+x['query_ms'] for x in samples];row[label]['cpu_ms']={'samples':s,'min':min(s),'median':statistics.median(s)}
   elif mode=='counts':
    cold=next(a for a in runs if a['tag']=='cold')['events'];warm=next(a for a in runs if a['tag']=='0')['events']
    sums={}
    for event in ['ferroscript-call-feedback','ferroscript-direct-calls']:
     sums[event]={k:sum(x.get(k,0) for x in cold.get(event,[])) for k in set(k for x in cold.get(event,[]) for k in x)}
    row[label]={'warm':warm.get('ferroscript-direct-call-counts',[{}])[-1], 'cold':cold.get('ferroscript-direct-call-counts',[{}])[-1],**sums}
   else:
    # Compare fresh, uncached drains, before code compiled in this run can
    # change which queued batches cache replay brings forward.
    cold_run=next(a for a in runs if a['tag']=='cold');cold=cold_run['events'];sites={}
    bounds=re.findall(r'ferroscript-tier0: (\d+) interpreted bodies',pathlib.Path(cold_run['log']).read_text());bound=int(bounds[0]) if bounds else 0
    for s in cold.get('ferroscript-call-profile',[]):
     if s['site'] is not None:sites[(s['caller'],s['site'])]=s
    row[label]={'program_function_bound':bound,'sites':[s for _,s in sorted(sites.items())]}
  if mode in ['tiered','native','feedback','page']:
   row['change_vs_baseline']={k:{e:100*(row[k][e]['median']/row['baseline'][e]['median']-1) for e in ['instructions','cycles']} for k in row if k!='baseline'}
   row['change_after_vs_previous']={e:100*(row['after'][e]['median']/row['previous'][e]['median']-1) for e in ['instructions','cycles']}
  if mode=='profile':
   f={(s['caller'],s['site']):s for s in row['full']['sites']};w={(s['caller'],s['site']):s for s in row['after']['sites']}
   mono=lambda d:{k:s for k,s in d.items() if s['state']=='mono' and s['target'] is not None and s['target']<row['full']['program_function_bound']}
   fm,wm=mono(f),mono(w);agree=[k for k in fm if k in wm and fm[k]['target']==wm[k]['target']];false=[k for k in wm if k in f and f[k]['state']=='poly']
   row['comparison']={'full_mono':len(fm),'window_mono':len(wm),'retained_correctly':len(agree),'retained_percent':100*len(agree)/len(fm) if fm else None,'false_mono':len(false),'false_mono_percent':100*len(false)/len(wm) if wm else None,'only_full_keys':len(f.keys()-w.keys()),'only_window_keys':len(w.keys()-f.keys())}
 if mode in ['tiered','native','feedback']:
  dest['aggregate']={label:{event:sum(row[label][event]['median'] for row in dest['workloads'].values()) for event in ['instructions','cycles']} for label in d['binaries']}
  dest['aggregate']['change']={label:{event:100*(dest['aggregate'][label][event]/dest['aggregate']['baseline'][event]-1) for event in ['instructions','cycles']} for label in d['binaries'] if label!='baseline'}
# Validate equivalent workload checksums independently of the timed numbers.
digests=collections.defaultdict(set);bad=[]
for p in R.glob('*.json'):
 if not re.match('(tiered|native|feedback|page|stats|counts|profile)-',p.name):continue
 try:d=json.loads(p.read_text())
 except ValueError:continue
 for r in d.get('runs',[]):
  if r['returncode']:bad.append(r)
  for line in pathlib.Path(r['log']).read_text().splitlines():
   if line.startswith('BENCH '):
    v=json.loads(line[6:]);digests[(r['name'],r['variant'])].add(v.get('digest'))
out['validation']={'failed_runs':bad,'digests':{f'{n}/{v}':sorted(s,key=str) for (n,v),s in digests.items()},'mismatching_digests':[f'{n}/{v}' for (n,v),s in digests.items() if len(s)!=1]}
(R/'summary.json').write_text(json.dumps(out,indent=2)+'\n')
for mode,d in out['modes'].items():
 print(mode,d['uptime_start'],d['uptime_end'])
 if mode in ['tiered','native','feedback','page']:
  for name,row in d['workloads'].items():print(name,{k:{e:round(v,4) for e,v in r.items()} for k,r in row['change_vs_baseline'].items()})
