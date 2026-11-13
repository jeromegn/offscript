#!/usr/bin/env python3
import pathlib,subprocess,os,sys
for name in sys.argv[1:]:
 path=pathlib.Path('tests/js')/(name+'.js'); expected=path.with_suffix('.stdout').read_text()
 for mode,flags,threshold in [('native',[],None),('tiered',['--tiered'],'2'),('interpreter',['--tiered'],'inf')]:
  env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(pathlib.Path("target/web-builtins/modes-cache").resolve()))
  if threshold:env['FERROSCRIPT_TIER_THRESHOLD']=threshold
  r=subprocess.run(['target/test262/ferroscript','run',*flags,str(path)],env=env,capture_output=True,text=True,timeout=120)
  out=pathlib.Path('target/web-builtins')/(name+'-'+mode+'.log');out.write_text(r.stdout+r.stderr)
  print(name,mode,'PASS' if r.returncode==0 and r.stdout==expected else 'FAIL',flush=True)
  if r.returncode or r.stdout!=expected:
   import difflib
   print(r.stderr);print(''.join(difflib.unified_diff(expected.splitlines(True),r.stdout.splitlines(True))));sys.exit(1)
