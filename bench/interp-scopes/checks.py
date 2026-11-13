#!/usr/bin/env python3
"""Required checks, sequentially, under the caller's foreground 24 GiB scope."""
import argparse,json,os,subprocess,sys,time
from pathlib import Path
parser=argparse.ArgumentParser();parser.add_argument('--only');parser.add_argument('--tag');options=parser.parse_args();selection=options.only
root=Path('target/interp-scopes')
cases=[('corpus-final-2',['test','--lib','--','tier0_js_corpus','--ignored','--nocapture'],{'FERROSCRIPT_TIER_THRESHOLD':'2','FERROSCRIPT_CHECK_ENCODE':'1'}),('corpus-final-inf',['test','--lib','--','tier0_js_corpus','--ignored','--nocapture'],{'FERROSCRIPT_TIER_THRESHOLD':'inf','FERROSCRIPT_CHECK_ENCODE':'1'}),('js-regressions-final',['test','--test','js_regressions'],{'FERROSCRIPT_JS_VARIANTS':'default,unoptimized'}),('lib-final',['test','--lib'],{})]
if selection:cases=[case for case in cases if case[0] in selection.split(',')]
if options.tag:cases=[(name.replace('final',options.tag),args,settings) for name,args,settings in cases]
with (root/'checks.jsonl').open('a',buffering=1) as out:
 for name,args,settings in cases:
  env=dict(os.environ)
  for key in ['FERROSCRIPT_TIER_THRESHOLD','FERROSCRIPT_CHECK_ENCODE','FERROSCRIPT_TIER0_BLOCK_SLOTS','FERROSCRIPT_TIER0_SCOPE_STATS']:env.pop(key,None)
  env.update(settings);start=time.monotonic();before=Path('/proc/loadavg').read_text().strip()
  print('starting',name,flush=True)
  with (root/(name+'.log')).open('w') as log:
   result=subprocess.run(['timeout','3000','scripts/agent-cargo.sh']+args,env=env,stdout=log,stderr=subprocess.STDOUT)
  row=dict(check=name,returncode=result.returncode,seconds=time.monotonic()-start,load_before=before,load_after=Path('/proc/loadavg').read_text().strip());out.write(json.dumps(row)+'\n');print(json.dumps(row),flush=True)
  if result.returncode:sys.exit(result.returncode)
