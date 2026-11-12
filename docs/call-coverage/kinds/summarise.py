from pathlib import Path
import json,statistics,collections,gzip,csv,hashlib
R=Path(__file__).resolve().parent

def desc(v):
 return {'samples':v,'min':min(v),'median':statistics.median(v),'max':max(v)} if v else None

def paired(mode,kind):
 d=json.loads((R/f'{mode}-baseline-{kind}.json').read_text());assert 'uptime_end' in d;out={}
 for n in dict.fromkeys(r['name'] for r in d['runs']):
  out[n]={}
  for k in ['baseline',kind]:
   rows=[r for r in d['runs'] if r['name']==n and r['label']==k and r['tag'].isdigit()]
   vs={v:{r['tag']:r for r in rows if r['variant']==v} for v in ['0','n']}
   tags=vs['0'].keys()&vs['n'].keys()
   out[n][k]={e:desc([vs['n'][i][e]-vs['0'][i][e] for i in sorted(tags)]) for e in ['instructions','cycles']}
  if all(out[n][k]['instructions'] for k in ['baseline',kind]):
   out[n]['gain']={e:100*(1-out[n][kind][e]['median']/out[n]['baseline'][e]['median']) for e in ['instructions','cycles']}
 return {'workloads':out,'binaries':d['binaries'],'load_start':d['uptime_start'],'load_end':d.get('uptime_end')}

def stats(kind):
 d=json.loads((R/f'stats-baseline-{kind}.json').read_text());assert 'uptime_end' in d;out={}
 for n in dict.fromkeys(r['name'] for r in d['runs']):
  out[n]={}
  for k in ['baseline',kind]:
   rows=[]
   for r in d['runs']:
    if r['name']!=n or r['label']!=k or not r['tag'].isdigit():continue
    ev=r['events'];cs=ev.get('ferroscript-tier-up-compile',[]);ins=ev.get('ferroscript-tier-up-install',[]);guards=ev.get('ferroscript-direct-calls',[])
    rows.append({'cpu_ms':sum(c['frontend_ms']+c['native_ms'] for c in cs),'text':sum(c['text'] for c in cs),'wasm':sum(c['wasm'] for c in cs),'functions':sum(len(c['ids']) for c in cs),'batches':len(cs),'first_install_ms':ins[0]['since_open_ms'] if ins else 0,'adapters':sum(c['added'] for c in ev.get('ferroscript-construct-adapters',[])),**{key:sum(c.get(key,0) for c in guards) for key in ['specialised','external','construct','construct_protocol']}})
   if rows:out[n][k]={key:desc([r[key] for r in rows]) for key in rows[0]}
 return {'workloads':out,'load_start':d['uptime_start'],'load_end':d.get('uptime_end')}

def counts(file):
 d=json.loads((R/file).read_text());assert 'uptime_end' in d;out={}
 for r in d['runs']:
  if r['tag']=='0':out.setdefault(r['name'],{})[r['label']]=r['events'].get('ferroscript-direct-call-counts',[{}])[-1]
 return out

def page(kind):
 d=json.loads((R/f'page-baseline-{kind}.json').read_text());assert 'uptime_end' in d;out={}
 for k in ['baseline',kind]:
  rows=[r for r in d['runs'] if r['label']==k and r['tag'].isdigit()];out[k]={e:desc([r[e] for r in rows]) for e in ['instructions','cycles']}
 out['added_percent']=100*(out[kind]['instructions']['median']/out['baseline']['instructions']['median']-1)
 return {'results':out,'load_start':d['uptime_start'],'load_end':d.get('uptime_end')}

out={'source_baseline':'449d550a runtime tree, fresh test262-profile build at 7abfa96d','arrow_prototype':'5c767623','constructor_source':'de4e4b77','main_merged':'5524de05','weights':[json.loads(l) for l in (R/'logs/census-summary.log').read_text().splitlines() if l.startswith('{')]}
for k in ['arrows','construct']:
 out[k]={m:paired(m,k) for m in ['tiered','native']};out[k]['stats']=stats(k);out[k]['page']=page(k)
out['existing_guard_totals']=counts('counts-guardtotals.json')
out['arrows']['counts']=counts('counts-baseline-arrows.json');out['construct']['counts']=counts('counts-baseline-construct-construct-off.json')
for n, row in out['existing_guard_totals'].items():
 c=row['guardtotals'];b=out['construct']['counts'][n]['baseline']
 assert all(c[k]==b[k] for k in b), (n,c,b)
out['input_hashes']={str(p):hashlib.sha256(p.read_bytes()).hexdigest() for p in [Path('/data/ferro-agents/shared-bench/page.js')]+[Path('/data/ferro-agents/shared-bench/wl')/f"{w['name']}.{v}.js" for w in out['weights'] for v in ['n','0']]}
out['digests']={}
for kind in ['arrows','construct']:
 for mode in ['tiered','native']:
  d=json.loads((R/f'{mode}-baseline-{kind}.json').read_text());groups=collections.defaultdict(set)
  for r in d['runs']:
   for line in Path(r['log']).read_text().splitlines():
    if line.startswith('BENCH '):groups[(r['name'],r['variant'])].add(json.loads(line[6:])['digest'])
  out['digests'][f'{mode}-{kind}']={'groups':len(groups),'matched':all(len(v)==1 for v in groups.values())}
(R/'summary.json').write_text(json.dumps(out,indent=2)+'\n')
with (R/'metrics.csv').open('w') as f:
 w=csv.writer(f,lineterminator='\n');w.writerow(['kind','mode','workload','binary','instructions_min','instructions_median','cycles_min','cycles_median'])
 for kind in ['arrows','construct']:
  for mode in ['tiered','native']:
   for n,t in out[kind][mode]['workloads'].items():
    for k in ['baseline',kind]:
     w.writerow([kind,mode,n,k,t[k]['instructions']['min'],t[k]['instructions']['median'],t[k]['cycles']['min'],t[k]['cycles']['median']])
for kind in ['arrows','construct']:
 ws=out[kind]['tiered']['workloads'];b=sum(t['baseline']['instructions']['median'] for t in ws.values());a=sum(t[kind]['instructions']['median'] for t in ws.values());s=out[kind]['stats']['workloads'];bt=sum(t['baseline']['text']['median'] for t in s.values());at=sum(t[kind]['text']['median'] for t in s.values());bc=sum(t['baseline']['cpu_ms']['median'] for t in s.values());ac=sum(t[kind]['cpu_ms']['median'] for t in s.values());print(kind,'aggregate I gain',100*(1-a/b),'text',bt,at,'CPU',bc,ac,'page',out[kind]['page']['results']['added_percent'])
print(out['digests'])
