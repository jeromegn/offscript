#!/usr/bin/env python3
"""Repeat the unchanged 375-record constructor sweep and retain differing rows."""
import argparse,collections,json,pathlib,subprocess
p=argparse.ArgumentParser();p.add_argument('--offscript',required=True);p.add_argument('--out',required=True);a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[3];source=root/'bench/intl/number-styles/other-options.js';node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
n=subprocess.run([node,'-e','global.print=console.log;require('+json.dumps(str(source))+')'],capture_output=True,text=True,check=True,timeout=180)
f=subprocess.run([a.offscript,'run',str(source)],capture_output=True,text=True,check=True,timeout=180)
reference=[json.loads(s) for s in n.stdout.splitlines()];actual=[json.loads(s) for s in f.stdout.splitlines()];assert len(reference)==len(actual)==375
rows=[{'row':i,'node':reference[i-1],'actual':actual[i-1],'only_key_order':reference[i-1]==actual[i-1]} for i,(x,y) in enumerate(zip(n.stdout.splitlines(),f.stdout.splitlines()),1) if x!=y];groups=collections.Counter(row['node'][0] for row in rows)
result={'records':375,'agreeing':375-len(rows),'differing':len(rows),'by_constructor':dict(groups),'differences':rows};pathlib.Path(a.out).write_text(json.dumps(result,indent=2,ensure_ascii=False)+'\n');print(json.dumps({k:v for k,v in result.items() if k!='differences'},indent=2))
