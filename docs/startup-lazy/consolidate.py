#!/usr/bin/env python3
"""Small, reviewable reductions; large receipts and profiles stay in target/."""
import collections,hashlib,json,pathlib,re,statistics
from measure import ROOT
from elf import sections
out=ROOT/'docs/startup-lazy';base=ROOT/'target/startup-lazy'
def save(name,x):
 p=out/name;p.write_text(json.dumps(x,indent=1)+'\n');assert p.stat().st_size<=102400,(p,p.stat().st_size)
def med(rows,f):return statistics.median(r[f] for r in rows)
shapes={}
labels=['size-base','fn256','fn1024','global256','global1024','web-none','web-four','text0','text1024','text4096','type-base','type128','type512','v7-base','private-fn256','private-fn1024','private-global256','private-global1024','skip-web-early']
for label in labels:
 receipt=json.load(open(base/label/'receipt.json'));shape={'binary_sha256':receipt['sha256'],'cpu':receipt['cpu'],'env':receipt['env'],'pass_load':receipt.get('pass_load'),'programs':{}}
 for line in (base/label/'empty-tiered.phase-0.txt').read_text().splitlines():
  b=line.split(',')
  if b[0]=='smeta':
   meta={k:int(v) for k,v in [s.split('=') for s in b[1:]]}
   if meta['functions']>4000:shape['runtime']=meta
  if b[0]=='skinds':kind={k:int(v) for k,v in [s.split('=') for s in b[1:]]}
  if b[0]=='sprobe' and b[1] in ['metadata decode','mapped locations and names','register module types','trace and trampoline maps','canonicalize runtime usage','module metadata and type release','unregister type collection']:
   # Largest module is the runtime, not small entry/shell modules.
   k=b[1];r={'instructions':int(b[2]),'cycles':int(b[3]),'minor':int(b[6])};spans=shape.setdefault('diagnostic_subphases',{});
   if k not in spans or r['instructions']>spans[k]['instructions']:spans[k]=r
 images=list((pathlib.Path(receipt['rows']['empty-tiered']['cache'])/'runtimes').glob('runtime-v*.cwasm'));p=max(images,key=lambda p:p.stat().st_size);sec=sections(p)
 shape['image_bytes']=p.stat().st_size;shape['sections']={k:v['bytes'] for k,v in sec.items()}
 for key,row in receipt['rows'].items():
  s={}
  for kind,fields in [('perf',['instructions:u','cycles:u','minor-faults:u','major-faults:u']),('time',['wall_ms','minor','major']),('rss',['minor','major'])]:
   for f in fields:
    if row[kind] and isinstance(row[kind][0].get(f),(int,float)):s[kind+'.'+f]=med(row[kind],f)
  if row['rss']:
   for f in row['rss'][0]['peak_kib']:s['peak.'+f]=statistics.median(r['peak_kib'][f] for r in row['rss'])
  shape['programs'][key]=s
 shapes[label]=shape
save('slopes.json',shapes)
for label,filename in [('paired-summary-final.json','experiments.json'),('entry-summary.json','entry-identity.json'),('retain-summary.json','retain-modules.json'),('reflection-summary.json','source-reflection.json')]:
 x=json.load(open(base/label));small={'binary_sha256':x['binary_sha256'],'cpu':x['cpu'],'loads':x['loads'],'rows':{}}
 for key,row in x['rows'].items():
  if key.endswith('/control'):continue
  s={}
  for field,v in row['saving'].items():
   if field in ['time.wall_ms','time.user_ms','time.sys_ms','time.minor','perf.instructions:u','perf.cycles:u','perf.minor-faults:u','rss.peak.RssAnon','rss.peak.RssFile']:
    s[field]={'median':v['median'],'mean':v['mean'],'ci95':v['ci95_median']}
  small['rows'][key]=s
 # Split main all-variants reductions by mode to keep each file small.
 if filename=='experiments.json':
  for mode in ['tiered','native']:save('experiments-'+mode+'.json',{**small,'rows':{k:v for k,v in small['rows'].items() if k.split('/')[0].endswith('-'+mode)}})
 else:save(filename,small)
x=json.load(open(base/'cold/receipt.json'));small={'load_start':x['load_start'],'load_end':x['load_end'],'cpu':x['cpu'],'rows':{}}
for key,r in x['rows'].items():
 small['rows'][key]={'file_bytes':r['file_bytes']}
 for cold in [False,True]:
  rows=[s for s in r['rows'] if s['cold']==cold];small['rows'][key]['cold' if cold else 'warm']={'reps':len(rows),**{f:med(rows,f) for f in ['wall_ms','user_ms','sys_ms','minor','major']},'residency_before':[s['residency_before'] for s in rows]}
save('cold.json',small)
for mode in ['elf','map']:
 x=json.load(open(base/f'lowrate-{mode}-summary.json'))
 for r in x.values():
  for v in r.values():v['symbols']=v['symbols'][:15]
 save(f'symbols-{mode}.json',x)
x=json.load(open(out/'faults.json'))
if '_limitations' not in x:
 for v in x.values():
  v['sampled_user_fault_events_median']=v.pop('total_user_faults_median');v['example']['sampled_user_fault_events']=v['example'].pop('total_user_faults')
 x['_limitations']='Fixed-period-1 user fault records were throttled at perf max sample rate 3000/s. Counts are incomplete lower bounds, NOT a fault census or unbiased region shares. Kernel-origin read-buffer faults are absent. Use wait4/phase fault counts and smaps for totals/residency.'
 save('faults.json',x)
# Keep phase smaps reductions (raw snapshots in target) separate from RSS peaks.
m=json.load(open(base/'mappings.json'))
for mode in ['tiered','native']:save('mappings-'+mode+'.json',{k:v for k,v in m.items() if k.endswith('-'+mode)})
(out/'mappings.json').unlink(missing_ok=True)
save('script-slope.json',json.load(open(base/'script-slope/summary.json')))
print('consolidated',len(shapes),'shapes')
