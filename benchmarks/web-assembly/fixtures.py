#!/usr/bin/env python3
"""Compare this lane's original JS regressions with their pinned Node goldens.

Binaries must be built separately with scripts/agent-cargo.sh. Every execution
is foreground, time limited and memory capped. No fetched suite is involved.
"""
import argparse,json,os,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary',default='target/release/ferroscript')
p.add_argument('--out',required=True)
p.add_argument('--modes',default='native,2,inf')
a=p.parse_args();out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
binary=str(Path(a.binary).resolve());rows=[]
for mode in a.modes.split(','):
 for file in sorted(Path('tests/js').glob('web-assembly-*.js')):
  env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(out/'cache'))
  for key in ['FERROSCRIPT_TIER_THRESHOLD','FERROSCRIPT_LAZY','FERROSCRIPT_WASM_TRACE','FERROSCRIPT_PERF_MAP']:env.pop(key,None)
  cmd=[binary,'run',str(file.resolve())]
  if mode!='native':env['FERROSCRIPT_TIER_THRESHOLD']=mode;cmd+=['--tiered']
  start=time.monotonic()
  r=subprocess.run(['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','180','taskset','-c','0,1,4,5',*cmd],env=env,capture_output=True,text=True,timeout=190)
  expected=file.with_suffix('.stdout').read_text();ok=r.returncode==0 and r.stdout==expected and 'error: guest' not in r.stderr
  (out/(mode+'-'+file.stem+'.log')).write_text(r.stdout+r.stderr)
  row=dict(mode=mode,file=str(file),passed=ok,exit=r.returncode,seconds=time.monotonic()-start);rows.append(row);print(json.dumps(row),flush=True)
  (out/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
print(json.dumps({'passed':sum(r['passed']for r in rows),'failed':sum(not r['passed']for r in rows),'cases':len(rows)}),flush=True)
raise SystemExit(any(not r['passed']for r in rows))
