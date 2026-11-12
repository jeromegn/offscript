import pathlib,subprocess,os,json,time
R=pathlib.Path(__file__).resolve().parents[2]/"target/spec-probe";records=[]
subprocess.run(['uptime'])
for variant in ['original','special']:
 c=R/'cache'/f'real-{variant}-sites';c.mkdir(mode=0o700,exist_ok=True,parents=True);c.chmod(0o700)
 for v in ['','-0']:
  e=os.environ.copy();e['FERROSCRIPT_CACHE_DIR']=str(c)
  with (R/'logs'/f'real-warm-{variant}{v}.log').open('w') as f:subprocess.run(['timeout','90',str(R/'bin/sites'),'run',str(R/f'real-{variant}{v}.wasm')],env=e,stdout=f,stderr=subprocess.STDOUT,check=True)
for rep in range(7):
 for variant in (['original','special'] if rep%2==0 else ['special','original']):
  for v in (['','-0'] if rep%2==0 else ['-0','']):
   log=R/'logs'/f'real-perf-{rep}-{variant}{v}.log';csv=log.with_suffix('.csv');e=os.environ.copy();e['FERROSCRIPT_CACHE_DIR']=str(R/'cache'/f'real-{variant}-sites')
   with log.open('w') as f:r=subprocess.run(['perf','stat','-x,','-e','instructions:u,cycles:u','-o',str(csv),'--','timeout','90',str(R/'bin/sites'),'run',str(R/f'real-{variant}{v}.wasm')],env=e,stdout=f,stderr=subprocess.STDOUT)
   d=dict(rep=rep,variant=variant,zero=bool(v),returncode=r.returncode,output=log.read_text())
   for line in csv.read_text().splitlines():
    x=line.split(',')
    if len(x)>2 and x[2] in ['instructions:u','cycles:u']:d[x[2].split(':')[0]]=int(x[0])
   records.append(d);print(json.dumps({k:v for k,v in d.items() if k!='output'}),flush=True)
(R/'perf-real.json').write_text(json.dumps(records,indent=2));subprocess.run(['uptime'])
