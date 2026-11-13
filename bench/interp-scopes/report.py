#!/usr/bin/env python3
"""Validate digests and summarize original-base and same-binary A/B evidence."""
import argparse,collections,csv,gzip,json,math,re,statistics
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--root',type=Path,default=Path('target/interp-scopes'));p.add_argument('--out',type=Path,default=Path('docs/interp-block-scopes'));p.add_argument('--prefix',default='final');p.add_argument('--source',default='b333725c');a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
names='app-objects app-classes app-functional app-json app-text app-vdom app-mapset tooling-acorn tooling-prettier zoo-richards zoo-raytrace zoo-deltablue zoo-navier-stokes'.split()
def read(name):
 if a.prefix!='final':
  name={'final-workloads':a.prefix+'-workloads','off-workloads':a.prefix+'-off-workloads','det-final-workloads':'det-'+a.prefix+'-workloads','det-off-workloads':'det-'+a.prefix+'-off-workloads','final-encoder':a.prefix+'-encoder','page-repeats':a.prefix+'-page-repeats','page-ab':a.prefix+'-page-ab','emission':a.prefix+'-emission','allocation':a.prefix+'-allocation'}.get(name,name)
 rows=[json.loads(l) for l in (a.root/(name+'.jsonl')).read_text().splitlines()]
 assert all(r['returncode']==0 for r in rows),name+' failed'
 return rows
def groups(rows):
 d=collections.defaultdict(list)
 for r in rows:d[r['mode'],Path(r['file']).name].append(r)
 return d
def instructions(rows):return statistics.median(r['counters']['instructions:u'] for r in rows)
def digest(s):
 m=re.search(r'"digest":("(?:[^"\\]|\\.)*")',s);assert m,'missing digest';return json.loads(m[1])
def percent(b,v):return 100*(v/b-1)
base=groups(read('base-workloads'));final=groups(read('final-workloads'));off=groups(read('off-workloads'))
det=[groups(read('det-'+label+'-workloads')) for label in ['base','final','off']]
workloads=[];default_tiered=[]
for mode in ['interp','tiered','native']:
 b,f,o=det if mode=='tiered' else [base,final,off]
 for name in names:
  key=mode,name+'.n.js';zero=mode,name+'.0.js'
  assert all(key in d and zero in d for d in [b,f,o]),(mode,name,'incomplete')
  for checked in [key,zero]:assert digest(b[checked][0]['stdout'])==digest(f[checked][0]['stdout'])==digest(o[checked][0]['stdout']),(mode,name,'digest differs')
  bv,fv,ov=[instructions(d[key])-instructions(d[zero]) for d in [b,f,o]]
  workloads.append(dict(mode=mode,case=name,before=bv,after=fv,off=ov,percent=percent(bv,fv),ab_percent=percent(ov,fv)))
for name in names:
 key='tiered',name+'.n.js';zero='tiered',name+'.0.js'
 for checked in [key,zero]:assert digest(base[checked][0]['stdout'])==digest(final[checked][0]['stdout'])==digest(off[checked][0]['stdout'])
 bv,fv,ov=[instructions(d[key])-instructions(d[zero]) for d in [base,final,off]]
 default_tiered.append(dict(case=name,before=bv,after=fv,off=ov,percent=percent(bv,fv),ab_percent=percent(ov,fv)))
enc=[];be,fe=groups(read('base-encoder')),groups(read('final-encoder'))
for mode in ['interp','tiered','native']:
 for name in ['ascii-long','ascii-short','mixed-long','mixed-short']:
  n=mode,'encode-'+name+'.n.js';z=mode,'encode-'+name+'.0.js'
  assert all(len(d[k])==3 for d in [be,fe] for k in [n,z])
  for key in [n,z]:assert all(r['stdout']==be[key][0]['stdout'] for r in be[key]+fe[key]),(mode,name,'encoder output differs')
  b=(instructions(be[n])-instructions(be[z]))/262144;f=(instructions(fe[n])-instructions(fe[z]))/262144
  enc.append(dict(mode=mode,case=name,before=b,after=f,percent=percent(b,f)))
page=[]
for file,labels in [('page-repeats',['base-page' if a.prefix=='final' else a.prefix+'-base-page',a.prefix+'-page']),('page-ab',['off-page' if a.prefix=='final' else a.prefix+'-off-page',a.prefix+'-page'])]:
 rows=read(file)
 for mode in sorted({r['mode'] for r in rows}):
  pairs=[[r for r in rows if r['mode']==mode and r['label']==label] for label in labels]
  assert len(pairs[0])==len(pairs[1]) and len(pairs[0])>=30
  assert all(r['stdout']==pairs[0][0]['stdout'] for rs in pairs for r in rs)
  b,f=map(instructions,pairs)
  med=lambda key:[statistics.median(r[key] for r in rs) for rs in pairs]
  fault=lambda event:[statistics.median(r['counters'].get(event,0) for r in rs) for rs in pairs]
  anon_diffs=[f['rssanon_kib']-b['rssanon_kib'] for b,f in zip(*pairs)];mean=statistics.mean(anon_diffs);se=statistics.stdev(anon_diffs)/math.sqrt(len(anon_diffs))
  page.append(dict(comparison=file,mode=mode,reps=len(pairs[0]),before=b,after=f,percent=percent(b,f),rssanon_kib=med('rssanon_kib'),rssanon_mean_delta_kib=mean,rssanon_mean_95ci_kib=[mean-1.96*se,mean+1.96*se],maxrss_kib=med('maxrss_kib'),page_faults=fault('page-faults:u'),minor_faults=fault('minor-faults:u'),major_faults=fault('major-faults:u'),major_faults_max=[max(r['counters'].get('major-faults:u',0) for r in rs) for rs in pairs]))
def counters(row,marker):
 return {k:int(v) for k,v in re.findall(r'(\w+)=(\d+)',next(d for d in row['diagnostics'] if marker in d))}
emission=[];er=read('emission')
for name in sorted({Path(r['file']).name for r in er}):
 result=dict(case=name)
 for setting in ['0','1']:
  rows=[r for r in er if r['label']==a.prefix+'-emission-'+setting and Path(r['file']).name==name];assert len(rows)==3
  bodies=[];times=[];occupied=[];traffic=[];enters=[];pairs_bytes=[];hops=[];metadata=[]
  for r in rows:
   bodies_r=[{k:int(v) for k,v in re.findall(r'(\w+)=(\d+)',d)} for d in r['diagnostics'] if 'tier0_body ' in d]
   g=counters(r,'gc capacity');s=counters(r,'block_scopes')
   bodies.append(sum(x['code_bytes'] for x in bodies_r));metadata.append(sum(x['layout_bytes'] for x in bodies_r))
   times.append(sum(float(m[1]) for d in r['diagnostics'] if (m:=re.search(r'tier0 deferred parse/scopes/emission\s+(\d+\.\d+) ms',d))))
   occupied.append(g['occupied_bytes']);traffic.append(g['occupied_bytes']+g.get('reclaimed_occupancy_bytes',0));enters.append(s['enter']);pairs_bytes.append(s['bytes']);hops.append(s['hops'])
  result['off' if setting=='0' else 'on']=dict(code_bytes=statistics.median(bodies),layout_bytes=statistics.median(metadata),emit_wall_ms_rounded_sum=statistics.median(times),occupied_bytes=statistics.median(occupied),allocated_bytes=statistics.median(traffic),enter=statistics.median(enters),scope_pair_bytes=statistics.median(pairs_bytes),hops=statistics.median(hops),loads=[r['load'] for r in rows])
 emission.append(result)
allocation=[]
if (a.root/(a.prefix+'-allocation.jsonl')).exists():
 ar=read('allocation')
 for mode in ['interp','tiered','native']:
  for name in names+['page']:
   filename=name+'.n.js' if name!='page' else 'page.js';pair=[];outputs=[]
   for setting in ['0','1']:
    rows=[r for r in ar if r['label']==a.prefix+'-allocation-'+setting and r['mode']==mode and Path(r['file']).name==filename];assert len(rows)==1,(name,mode,setting)
    row=rows[0];outputs.append(row['stdout']);gc=counters(row,'gc capacity');scopes=counters(row,'block_scopes')
    pair.append(dict(enter_scope_objects=2*scopes['enter'],scope_pair_bytes=scopes['bytes'],allocated_bytes=gc['occupied_bytes']+gc['reclaimed_occupancy_bytes'],occupied_bytes=gc['occupied_bytes'],gc_resident_bytes=gc.get('resident_bytes'),gc_capacity_bytes=gc['capacity'],hops=scopes['hops'],bytecode_bytes=sum(int(m[1]) for d in row['diagnostics'] if (m:=re.search(r'tier0_body code_bytes=(\d+)',d)))))
   assert (outputs[0]==outputs[1] if name=='page' else digest(outputs[0])==digest(outputs[1])),(name,mode,'allocation diagnostic digest differs')
   allocation.append(dict(mode=mode,case=name,off=pair[0],on=pair[1]))
if allocation:(a.out/'allocation-results.json.gz').write_bytes(gzip.compress((json.dumps(allocation,indent=2)+'\n').encode(),mtime=0))
promotion=[];encoder_allocation=[]
if (a.root/'promotion.jsonl').exists():
 pr=read('promotion');pg=[groups([r for r in pr if r['label']=='promotion-'+label]) for label in ['base','off','on']]
 for name in ['ascii-long','ascii-short','mixed-long','mixed-short']:
  n='tiered','encode-'+name+'.n.js';z='tiered','encode-'+name+'.0.js'
  assert all(len(d[k])==3 for d in pg for k in [n,z])
  assert all(r['stdout']==pg[0][n][0]['stdout'] for d in pg for r in d[n])
  b,o,f=[(instructions(d[n])-instructions(d[z]))/262144 for d in pg]
  promotion.append(dict(case=name,before=b,off=o,after=f,percent=percent(b,f),ab_percent=percent(o,f)))
if (a.root/'encoder-allocation.jsonl').exists():
 ar=read('encoder-allocation')
 for name in ['ascii-long','ascii-short','mixed-long','mixed-short']:
  pair=[]
  for setting in ['0','1']:
   rows=[next(r for r in ar if r['label']=='encoder-allocation-'+setting and Path(r['file']).name=='encode-'+name+'.'+suffix+'.js') for suffix in ['n','0']]
   gc=[counters(r,'gc capacity') for r in rows];sc=[counters(r,'block_scopes') for r in rows]
   traffic=[g['occupied_bytes']+g['reclaimed_occupancy_bytes'] for g in gc]
   pair.append(dict(enter_scope_objects=2*(sc[0]['enter']-sc[1]['enter']),scope_pair_bytes=sc[0]['bytes']-sc[1]['bytes'],gc_allocated_bytes=traffic[0]-traffic[1]))
  encoder_allocation.append(dict(case=name,off=pair[0],on=pair[1]))
summary=dict(baseline='98287ce1',measured_source=a.source,tiered_workloads='FERROSCRIPT_TIER_DETERMINISTIC=1; threshold 1000',tiered_encoder_page='default policy; threshold 1000',encoder=enc,workloads=workloads,default_tiered=default_tiered,page=page,emission=emission,promotion=promotion,encoder_allocation=encoder_allocation,allocation='allocation-results.json.gz' if allocation else None,geomean={mode:100*(math.prod(r['after']/r['before'] for r in workloads if r['mode']==mode)**(1/13)-1) for mode in ['interp','tiered','native']},ab_geomean={mode:100*(math.prod(r['after']/r['off'] for r in workloads if r['mode']==mode)**(1/13)-1) for mode in ['interp','tiered','native']})
(a.out/'results.json').write_text(json.dumps(summary,indent=2)+'\n')
lines=['| Workload | Interpreter before (G) | After (G) | Change | A/B change | Tiered change | Tiered A/B | Native change |','| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |']
for name in names:
 lookup=lambda mode:next(r for r in workloads if r['mode']==mode and r['case']==name)
 i,t,n=map(lookup,['interp','tiered','native'])
 lines.append(f"| {name} | {i['before']/1e9:.5f} | {i['after']/1e9:.5f} | {i['percent']:+.3f}% | {i['ab_percent']:+.3f}% | {t['percent']:+.3f}% | {t['ab_percent']:+.3f}% | {n['percent']:+.3f}% |")
(a.out/'workloads.md').write_text('\n'.join(lines)+'\n')
if allocation:
 lines=['| Input | Interpreter EnterScope objects off → on | GC allocation bytes off → on | Bytecode bytes off → on |','| --- | ---: | ---: | ---: |']
 for r in allocation:
  if r['mode']!='interp':continue
  b,f=r['off'],r['on'];lines.append(f"| {r['case']} | {b['enter_scope_objects']:,} → {f['enter_scope_objects']:,} | {b['allocated_bytes']:,} → {f['allocated_bytes']:,} | {b['bytecode_bytes']:,} → {f['bytecode_bytes']:,} |")
 (a.out/'allocations.md').write_text('\n'.join(lines)+'\n')
with (a.out/'results.csv').open('w') as out:
 writer=csv.DictWriter(out,fieldnames=['mode','case','before','after','off','percent','ab_percent'],lineterminator='\n');writer.writeheader();writer.writerows(workloads)
print(json.dumps({k:summary[k] for k in ['geomean','ab_geomean','page']},indent=2))
