import os,sys,pathlib,subprocess,json,time,statistics
R=pathlib.Path(__file__).resolve().parents[2]/"target/spec-probe"
NAMES='app-objects app-classes app-functional app-json app-text app-vdom app-mapset tooling-acorn tooling-prettier zoo-richards zoo-raytrace zoo-deltablue zoo-navier-stokes page'.split()
WL=pathlib.Path('/data/ferro-agents/shared-bench/wl')
subprocess.run(['uptime'])
kind=sys.argv[1]
records=[]
def run(label,exe,path,env,measure=False,tag=''):
 log=R/'logs'/f'perf-{kind}-{label}-{tag}.log';csv=log.with_suffix('.csv')
 cmd=['timeout','180',str(exe),'run']+(['--tiered'] if kind=='tiered' or label=='page' else [])+[str(path)]
 if measure:cmd=['perf','stat','-x,','-e','instructions:u,cycles:u','-o',str(csv),'--']+cmd
 start=time.time()
 with log.open('w') as f:p=subprocess.run(cmd,env=env,stdout=f,stderr=subprocess.STDOUT)
 text=log.read_text();ok=p.returncode==0 and not 'error:' in text
 d=dict(label=label,tag=tag,seconds=time.time()-start,ok=ok,returncode=p.returncode,output=text)
 if measure and csv.exists():
  for line in csv.read_text().splitlines():
   x=line.split(',')
   if len(x)>2 and x[2] in ['instructions:u','cycles:u']:
    try:d[x[2].split(':')[0]]=int(x[0])
    except ValueError:pass
 records.append(d)
 print(json.dumps({k:v for k,v in d.items() if k!='output'}),flush=True)
 if not ok:print(text[-2000:],flush=True)
 return d
if kind=='kernels':
 modes=json.loads((R/'kernel-modes.json').read_text())
 kernel_n=int(os.environ.get('SPEC_KERNEL_N','1000000')); kernel_tag=os.environ.get('SPEC_KERNEL_LABEL','kernels')
 for mode,label in enumerate(modes):
  c=R/'cache'/f'kernel-{label}-{kernel_tag}';c.mkdir(parents=True,exist_ok=True,mode=0o700);c.chmod(0o700)
  e=os.environ.copy();e.update(FERROSCRIPT_CACHE_DIR=str(c),FERROSCRIPT_SPEC_KERNEL=f'{mode},100')
  run(label,R/'bin/kernels',R/'kernel.js',e,tag='warm100')
 for rep in range(7):
  for mode in (range(len(modes)) if rep%2==0 else reversed(range(len(modes)))):
   label=modes[mode];e=os.environ.copy();e.update(FERROSCRIPT_CACHE_DIR=str(R/'cache'/f'kernel-{label}-{kernel_tag}'))
   for n in ([0,kernel_n] if rep%2==0 else [kernel_n,0]):
    e['FERROSCRIPT_SPEC_KERNEL']=f'{mode},{n}'
    run(label,R/'bin/kernels',R/'kernel.js',e,True,f'{rep}-{n}')
else:
 for label in NAMES:
  c=R/'cache'/f'{label}-base-{kind}';c.mkdir(parents=True,exist_ok=True,mode=0o700);c.chmod(0o700)
  e=os.environ.copy();e.update(FERROSCRIPT_CACHE_DIR=str(c))
  if kind=='tiered':e.update(FERROSCRIPT_TIER_DETERMINISTIC='1')
  paths={v: WL/f'{label}.{v}.js' for v in ['0','n']}
  if label=='page':paths={'n':pathlib.Path('/data/ferro-agents/shared-bench/page.js')}
  for v,p in paths.items():
   run(label,R/'bin/base',p,e,tag='warm-'+v)
   if kind=='tiered':run(label,R/'bin/base',p,e,tag='settle-'+v)
  for rep in range(3):
   for v in (list(paths) if rep%2==0 else reversed(list(paths))):run(label,R/'bin/base',paths[v],e,True,f'{rep}-{v}')
(R/f'perf-{kind}.json').write_text(json.dumps(records,indent=2))
subprocess.run(['uptime'])
