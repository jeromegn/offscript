#!/usr/bin/env python3
"""Three cold tier-cache compiles with warm runtime caches, alternating A/B.
Uses only disposable, task-owned cache directories from measure.py's stats run.
"""
import json,os,pathlib,subprocess,sys
root=pathlib.Path(sys.argv[1]).resolve()
info=json.loads((root/'stats.json').read_text()); rows=[]
names=list(dict.fromkeys(r['name'] for r in info['runs']))
for rep in range(3):
 for name in names:
  for label in (('before','after') if rep%2==0 else ('after','before')):
   exe=info['binaries'][label]['path'];sha=info['binaries'][label]['sha256'][:12]
   cache=pathlib.Path(info.get('cache_root', str(root/'cache')))/f'{name}-{label}-stats-{sha}'
   # Do not remove runtime images, names, source metadata or unrelated files.
   for p in (cache/'runtimes').iterdir():
    if '-T' in p.name and p.suffix in ('.tier','.tierindex'):p.unlink()
   env=os.environ.copy();env.update(FERROSCRIPT_CACHE_DIR=str(cache),FERROSCRIPT_TIER_STATS='1',FERROSCRIPT_TIER_DETERMINISTIC='1',FERROSCRIPT_TIER_SETTLE_MS='1000',FERROSCRIPT_DIRECT_CALLS='0' if label=='before' else '1')
   log=root/'logs'/f'compile-{name}-{label}-{rep}.log'
   cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=8G','-p','MemorySwapMax=0','--','timeout','240','taskset','-c','14',exe,'run','--tiered',f'/data/ferro-agents/shared-bench/wl/{name}.n.js']
   with log.open('w') as f:p=subprocess.run(cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
   events=[json.loads(line.split(': ',1)[1]) for line in log.read_text().splitlines() if line.startswith('ferroscript-tier-up-compile: ')]
   row=dict(name=name,label=label,rep=rep,returncode=p.returncode,frontend_ms=sum(e['frontend_ms'] for e in events),native_ms=sum(e['native_ms'] for e in events),text=sum(e['text'] for e in events),wasm=sum(e['wasm'] for e in events),batches=len(events),log=str(log))
   rows.append(row);print(json.dumps(row),flush=True)
   (root/'compile.json').write_text(json.dumps(rows,indent=2)+'\n')
   if p.returncode or not events:raise RuntimeError(log.read_text()[-4000:])
