#!/usr/bin/env python3
"""Compare class-group regressions in the three CLI modes to Node output."""
import subprocess,pathlib,os,sys,json
out=pathlib.Path('target/web-streams'); out.mkdir(exist_ok=True)
for name in sys.argv[1:]:
 path=pathlib.Path('tests/js')/(name+'.js'); expected=path.with_suffix('.stdout').read_text()
 for mode,threshold in [('native',None),('tiered','2'),('interpreter','inf')]:
  env=dict(os.environ)
  command=['target/test262/ferroscript','run',str(path)]
  if threshold is not None:env['FERROSCRIPT_TIER_THRESHOLD']=threshold;command.append('--tiered')
  command=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','240']+command
  r=subprocess.run(command,env=env,text=True,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
  (out/(name+'-'+mode+'.log')).write_text(r.stdout+r.stderr)
  match=r.returncode==0 and r.stdout==expected
  print(json.dumps({'test':name,'mode':mode,'exit':r.returncode,'match':match}),flush=True)
  if not match: print(r.stdout+r.stderr);sys.exit(1)
