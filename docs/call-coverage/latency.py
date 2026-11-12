import pathlib,json,os,subprocess,time
R=pathlib.Path(os.environ.get("DIRECT_ROOT", str(pathlib.Path(__file__).resolve().parent))).resolve()
stats=json.loads((R/'stats-baseline-pull.json').read_text());names=list(dict.fromkeys(r['name'] for r in stats['runs']));out={'runs':[],'uptime_start':subprocess.check_output(['uptime'],text=True).strip()}
for n in names:
 for rep in range(3):
  for label in (['baseline','pull'] if rep%2==0 else ['pull','baseline']):
   cache=pathlib.Path(next(r['cache'] for r in stats['runs'] if r['name']==n and r['label']==label))
   for p in (cache/'runtimes').glob('*'):
    if '-T' in p.name and p.suffix in ['.tier','.tierindex']:p.unlink()
   env=os.environ.copy();env.update(FERROSCRIPT_CACHE_DIR=str(cache),FERROSCRIPT_TIER_DETERMINISTIC='1',FERROSCRIPT_TIER_SETTLE_MS='1000',FERROSCRIPT_TIER_STATS='1',FERROSCRIPT_DIRECT_CALLS='1')
   env.pop('FERROSCRIPT_TIER_THRESHOLD',None);env.pop('FERROSCRIPT_DIRECT_CALL_STATS',None)
   cmd=['systemd-run','--user','--scope','-q','-p','MemoryMax=8G','-p','MemorySwapMax=0','--','timeout','240','taskset','-c','15',str(R/'bin'/label),'run','--tiered',f'/data/ferro-agents/shared-bench/wl/{n}.n.js']
   log=R/'logs'/f'latency-{n}-{label}-{rep}.log';first=None;queued=None;start=time.monotonic_ns()
   with log.open('w') as f:
    proc=subprocess.Popen(cmd,env=env,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True)
    for line in proc.stdout:
     if first is None and line.startswith('ferroscript-tier-up-install: '):
      first=(time.monotonic_ns()-start)/1e6;queued=json.loads(line.split(': ',1)[1])['since_open_ms']
     f.write(line)
    rc=proc.wait()
   row=dict(name=n,label=label,rep=rep,process_to_first_native_ms=first,queue_to_first_native_ms=queued,returncode=rc);out['runs'].append(row);(R/'latency.json').write_text(json.dumps(out,indent=2)+'\n');print(row,flush=True)
   if rc:raise RuntimeError(log)
out['uptime_end']=subprocess.check_output(['uptime'],text=True).strip();(R/'latency.json').write_text(json.dumps(out,indent=2)+'\n')
