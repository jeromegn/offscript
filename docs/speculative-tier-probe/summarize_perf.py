import pathlib,json,statistics,re
R=pathlib.Path(__file__).resolve().parents[2]/"target/spec-probe"
out={}
for kind in ['kernels','native','tiered']:
 p=R/f'perf-{kind}.json'
 if not p.exists():continue
 records=json.loads(p.read_text());res={}
 labels=list(dict.fromkeys(r['label'] for r in records))
 for label in labels:
  rs=[r for r in records if r['label']==label and 'instructions' in r and r['ok']]
  pairs=[]
  for rep in range(7 if kind=='kernels' else 3):
   data={r['tag'].split('-',1)[1]:r for r in rs if r['tag'].startswith(str(rep)+'-')}
   a=next((v for k,v in data.items() if k!='0'),None) if kind=='kernels' else data.get('n');b=data.get('0',{})
   if a:pairs.append({k:a[k]-b.get(k,0) for k in ['instructions','cycles']})
  if not pairs:continue
  denom=int(next(r['tag'].split('-')[1] for r in rs if not r['tag'].endswith('-0'))) if kind=='kernels' else 1
  row={k:{'min':min(p[k] for p in pairs)/denom,'median':statistics.median(p[k] for p in pairs)/denom,'max':max(p[k] for p in pairs)/denom} for k in ['instructions','cycles']}
  row['pairs']=pairs;res[label]=row
  print(kind,label,'ins',round(row['instructions']['median'],3),'cycles',round(row['cycles']['min'],3),round(row['cycles']['median'],3))
 out[kind]=res
(R/'perf-summary.json').write_text(json.dumps(out,indent=2))
