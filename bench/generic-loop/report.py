#!/usr/bin/env python3
"""Summarize completed instruction runs and check all observable digests."""
import argparse,collections,csv,json,math,re,statistics
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--root',type=Path,default=Path('target/generic-loop'));p.add_argument('--final',default='checked');p.add_argument('--out',type=Path,default=Path('docs/generic-loop'));a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
def read(name):
 rows=[json.loads(line) for line in (a.root/(name+'.jsonl')).read_text().splitlines()]
 assert all(r['returncode']==0 for r in rows),name+' has errors'
 return rows
def group(rows):
 result=collections.defaultdict(list)
 for row in rows:
  if row['rep']>=0:result[row.get('mode',''),Path(row['file']).name].append(row)
 return result
def median(rows):return statistics.median(r['instructions'] for r in rows)
def change(before,after):return 100*(after/before-1)
base=group(read('base-repeat'));final_rows=read(a.final+'-encode');final=group(final_rows)
node={Path(r['file']).name:r['stdout'] for r in [json.loads(l) for l in (a.root/'node-digests.jsonl').read_text().splitlines()]}
for row in final_rows:
 name=Path(row['file']).name
 expected=node[name] if name in node else Path(row['file']).with_suffix('.stdout').read_text()
 assert row['stdout']==expected,(row['mode'],name,'stdout differs from Node')
cases=['encode-ascii-long','encode-ascii-short','encode-mixed-long','encode-mixed-short','scan-ascii-long','fill-ascii-long','hex-ascii-long'];encoder=[]
for mode in ['native','tiered','interp']:
 for case in cases:
  b=(median(base[mode,case+'.n.js'])-median(base[mode,case+'.0.js']))/262144
  f=(median(final[mode,case+'.n.js'])-median(final[mode,case+'.0.js']))/262144
  assert len(final[mode,case+'.n.js'])==3 and len(final[mode,case+'.0.js'])==3
  encoder.append(dict(mode=mode,case=case,before=b,after=f,percent=change(b,f)))
names=['app-objects','app-classes','app-functional','app-json','app-text','app-vdom','app-mapset','tooling-acorn','tooling-prettier','zoo-richards','zoo-raytrace','zoo-deltablue','zoo-navier-stokes']
bw=group(read('base-workloads'));fw=group(read(a.final+'-workloads'));workloads=[]
def digest(text):
 match=re.search(r'"digest":("(?:[^"\\]|\\.)*")',text)
 assert match,'missing BENCH digest'
 return json.loads(match[1])
for mode in ['native','tiered']:
 for name in names:
  b=median(bw[mode,name+'.n.js'])-median(bw[mode,name+'.0.js'])
  f=median(fw[mode,name+'.n.js'])-median(fw[mode,name+'.0.js'])
  assert digest(bw[mode,name+'.n.js'][0]['stdout'])==digest(fw[mode,name+'.n.js'][0]['stdout']),(mode,name,'digest mismatch')
  workloads.append(dict(mode=mode,case=name,before=b,after=f,percent=change(b,f)))
page_rows=read(a.final+'-page-repeats');page=[]
for mode in ['native','tiered']:
 b=[r for r in page_rows if r['label']=='base' and r['mode']==mode]
 f=[r for r in page_rows if r['label']==a.final and r['mode']==mode]
 assert len(b)==5 and len(f)==5,(mode,'missing page repetitions')
 assert all(r['stdout']==b[0]['stdout'] for r in b+f)
 before,after=median(b),median(f);page.append(dict(mode=mode,before=before,after=after,percent=change(before,after)))
compile_rows=read('compile');compiles=[]
for name in ['encode-ascii-long.n.js','tooling-acorn.n.js','page.js']:
 b=[r for r in compile_rows if r['rep']>=0 and Path(r['file']).name==name and r['label']=='base']
 f=[r for r in compile_rows if r['rep']>=0 and Path(r['file']).name==name and r['label']==a.final]
 assert len(b)==len(f)==3
 compiles.append(dict(case=name,before=median(b),after=median(f),percent=change(median(b),median(f)),before_wasm=b[0]['wasm_bytes'],after_wasm=f[0]['wasm_bytes'],before_peak_kib=statistics.median(r['maxrss_kib'] for r in b),after_peak_kib=statistics.median(r['maxrss_kib'] for r in f)))
def regression_count(name):
 match=re.search(r'js regressions: (\d+) passed; (\d+) failed', (a.root/name).read_text())
 assert match and int(match[2])==0,name+' incomplete or failed'
 return int(match[1])
regressions=dict(full=regression_count('js-regressions-final.log'),final_selection=regression_count('js-regressions-checked.log'),all_mode_cases=len({(r['mode'],r['file']) for r in final_rows if Path(r['file']).name.startswith('generic-loop-')}))
summary=dict(chars=262144,encoder=encoder,workloads=workloads,page=page,compile=compiles,geomean={mode:100*(math.prod(r['after']/r['before'] for r in workloads if r['mode']==mode)**(1/13)-1) for mode in ['native','tiered']},regressions=regressions)
(a.out/'results.json').write_text(json.dumps(summary,indent=2)+'\n')
with (a.out/'results.csv').open('w') as out:
 writer=csv.DictWriter(out,fieldnames=['group','mode','case','before','after','percent'],lineterminator='\n');writer.writeheader()
 for kind,rows in [('encoder',encoder),('workload',workloads),('page',[dict(r,case='page') for r in page])]:
  for row in rows:writer.writerow(dict(row,group=kind))
lines=['| Workload | Native before (G) | After (G) | Change | Tiered before (G) | After (G) | Change |','| --- | ---: | ---: | ---: | ---: | ---: | ---: |']
for name in names:
 n=next(r for r in workloads if r['case']==name and r['mode']=='native');t=next(r for r in workloads if r['case']==name and r['mode']=='tiered')
 lines.append(f"| {name} | {n['before']/1e9:.5f} | {n['after']/1e9:.5f} | {n['percent']:+.3f}% | {t['before']/1e9:.5f} | {t['after']/1e9:.5f} | {t['percent']:+.3f}% |")
(a.out/'workloads.md').write_text('\n'.join(lines)+'\n')
print(json.dumps({'geomean':summary['geomean'],'page':page,'validated_encoder_rows':len(final_rows),'workloads':len(workloads)},indent=2))
