#!/usr/bin/env python3
"""Isolate uncached Intl guest native compilation; remove only our temp files."""
import argparse,json,os,pathlib,re,statistics,subprocess,tempfile
p=argparse.ArgumentParser();p.add_argument('--reference',required=True);p.add_argument('--offscript',required=True);p.add_argument('--out',required=True);a=p.parse_args();root=pathlib.Path(__file__).resolve().parents[3];results={}
with tempfile.TemporaryDirectory(dir=root/'target',prefix='intl-cold-engine-') as tmp:
 directory=pathlib.Path(tmp);script=directory/'probe.js';script.write_text('print(new Intl.NumberFormat("en-US").format(1234.5));')
 for key,binary in [('before',a.reference),('after',a.offscript)]:
  cache=directory/key;cache.mkdir(mode=0o700);env={**os.environ,'OFFSCRIPT_CACHE_DIR':str(cache)}
  subprocess.run([binary,'run',str(script)],env=env,capture_output=True,text=True,check=True,timeout=180)
  samples=[]
  for _ in range(3):
   files=list(cache.rglob('runtime-engine-Intl*.cwasm'));assert len(files)==1,files
   for path in files:path.unlink()
   row={}
   for mode in ['cold','warm']:
    r=subprocess.run(['taskset','-c','2','perf','stat','-x,','-e','instructions:u','--',binary,'run',str(script)],env=env,capture_output=True,text=True,check=True,timeout=180)
    assert r.stdout=='1,234.5\n',r.stdout
    row[mode]=int(re.search(r'(?m)^(\d+),,instructions:u,',r.stderr)[1])
   row['extra']=row['cold']-row['warm'];samples.append(row)
  results[key]={'samples':samples,'median_extra':statistics.median(x['extra'] for x in samples)}
pathlib.Path(a.out).write_text(json.dumps(results,indent=2)+'\n');print(json.dumps(results,indent=2))
