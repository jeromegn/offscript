from pathlib import Path
import subprocess,os,json,hashlib
r=Path(__file__).resolve().parent
expected=Path('tests/js/direct-call-feedback.stdout').read_text()
for label in os.environ.get('DIRECT_LABELS','arrows construct').split():
 for mode in ['native','interpreter','tiered']:
  cache=r/'cache'/(f'direct-{label}-{mode}-'+hashlib.sha256((r/'bin'/label).read_bytes()).hexdigest()[:12]);cache.mkdir(mode=0o700,exist_ok=True);cache.chmod(0o700)
  env=os.environ.copy();env.update(FERROSCRIPT_CACHE_DIR=str(cache),FERROSCRIPT_TIER_DETERMINISTIC='1',FERROSCRIPT_TIER_SETTLE_MS='1000',FERROSCRIPT_DIRECT_CALL_STATS='1')
  if mode=='interpreter':env['FERROSCRIPT_TIER_THRESHOLD']='inf'
  else:env.pop('FERROSCRIPT_TIER_THRESHOLD',None)
  cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','300',str(r/'bin'/label),'run']+([] if mode=='native' else ['--tiered'])+['tests/js/direct-call-feedback.js']
  p=subprocess.run(cmd,env=env,text=True,capture_output=True)
  (r/'logs'/f'direct-{label}-{mode}-final.stdout').write_text(p.stdout)
  (r/'logs'/f'direct-{label}-{mode}-final.stderr').write_text(p.stderr)
  print(json.dumps({'binary':label,'mode':mode,'returncode':p.returncode,'matches_node':p.stdout==expected,'stderr':p.stderr[-500:]}),flush=True)
  if p.returncode or p.stdout!=expected:raise RuntimeError('regression mismatch')
