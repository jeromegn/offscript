from pathlib import Path
import os,subprocess,json,hashlib
r=Path(__file__).resolve().parent
for label in os.environ.get('DIRECT_LABELS','baseline construct').split():
 for mode in ['native','interpreter','tiered']:
  sha=hashlib.sha256((r/'bin'/label).read_bytes()).hexdigest()[:12]
  cache=r/'cache'/f'stack-{label}-{mode}-{sha}';cache.mkdir(mode=0o700,exist_ok=True);cache.chmod(0o700)
  env=os.environ.copy();env.update(FERROSCRIPT_CACHE_DIR=str(cache),FERROSCRIPT_TIER_DETERMINISTIC='1',FERROSCRIPT_DIRECT_CALL_STATS='1')
  if mode=='interpreter':env['FERROSCRIPT_TIER_THRESHOLD']='inf'
  cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','300',str(r/'bin'/label),'run']+([] if mode=='native' else ['--tiered'])+[str(r/'constructor-stack.js')]
  p=subprocess.run(cmd,env=env,text=True,capture_output=True)
  (r/'logs'/f'stack-{label}-{mode}.stdout').write_text(p.stdout);(r/'logs'/f'stack-{label}-{mode}.stderr').write_text(p.stderr)
  print(json.dumps({'label':label,'mode':mode,'returncode':p.returncode,'matches_node':p.stdout==(r/'constructor-stack.stdout').read_text(),'stderr':p.stderr[-500:]}),flush=True)
  if p.returncode or p.stdout!=(r/'constructor-stack.stdout').read_text():raise RuntimeError('stack mismatch')
