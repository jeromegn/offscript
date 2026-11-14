#!/usr/bin/env python3
"""Warm startup receipts. Timing, PMU and RSS are separate passes; no Test262.
Example: python3 docs/startup-lazy/measure.py --binary target/release/ferroscript --label baseline --reps 15
"""
import argparse, hashlib, json, os, pathlib, random, resource, statistics, subprocess, time
ROOT=pathlib.Path(__file__).resolve().parents[2]
BENCH=pathlib.Path('/data/ferro-agents/shared-bench')
PROGRAMS={'empty':ROOT/'docs/startup-lazy/empty.js','log':ROOT/'docs/startup-lazy/log.js',
 'page':BENCH/'page.js','objects':BENCH/'wl/app-objects.0.js','vdom':BENCH/'wl/app-vdom.0.js',
 'acorn':BENCH/'wl/tooling-acorn.0.js'}
def spawn(cmd,env,cpu,sample=False,log=None):
    prior=os.sched_getaffinity(0);os.sched_setaffinity(0,{cpu})
    start=time.perf_counter_ns()
    actions=[(os.POSIX_SPAWN_OPEN,1,str(log) if log else '/dev/null',os.O_WRONLY|os.O_CREAT|os.O_TRUNC,0o600),(os.POSIX_SPAWN_DUP2,1,2)]
    pid=os.posix_spawn(str(cmd[0]),list(map(str,cmd)),env,file_actions=actions)
    os.sched_setaffinity(0,prior)
    peaks={'RssAnon':0,'RssFile':0,'VmRSS':0,'Threads':0};gaps=[];last=time.perf_counter_ns()
    if sample:
        while True:
            result=os.wait4(pid,os.WNOHANG)
            if result[0]: break
            try:
                status=pathlib.Path(f'/proc/{pid}/status').read_text()
                for line in status.splitlines():
                    key,_,val=line.partition(':')
                    if key in peaks: peaks[key]=max(peaks[key],int(val.split()[0]))
            except (FileNotFoundError,ProcessLookupError): pass
            now=time.perf_counter_ns();gaps.append((now-last)/1e6);last=now
            time.sleep(.00015)
    else: result=os.wait4(pid,0)
    wall=(time.perf_counter_ns()-start)/1e6;_,status,u=result
    row={'wall_ms':wall,'user_ms':u.ru_utime*1000,'sys_ms':u.ru_stime*1000,
      'minor':u.ru_minflt,'major':u.ru_majflt,'maxrss_kib':u.ru_maxrss,'exit':os.waitstatus_to_exitcode(status)}
    if sample:row.update(peak_kib=peaks,max_sample_gap_ms=max(gaps,default=0))
    return row

def perf(cmd,env,cpu,path):
    events='instructions:u,instructions:k,cycles:u,cycles:k,minor-faults,major-faults'
    subprocess.run(['taskset','-c',str(cpu),'perf','stat','-x',';','-o',str(path),'-e',events,'--',*map(str,cmd)],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True)
    row={}
    for line in path.read_text().splitlines():
        bits=line.split(';')
        if len(bits)>2 and not line.startswith('#'):
            try: row[bits[2]]=float(bits[0].replace(',',''))
            except ValueError: row[bits[2]]=bits[0]
    return row

def main():
    p=argparse.ArgumentParser();p.add_argument('--binary',default='target/release/ferroscript');p.add_argument('--label',required=True)
    p.add_argument('--reps',type=int,default=15);p.add_argument('--cpu',type=int,default=14);p.add_argument('--programs',default=','.join(PROGRAMS));p.add_argument('--modes',default='tiered,native')
    p.add_argument('--env',action='append',default=[]);p.add_argument('--cache-label');p.add_argument('--passes',default='time,perf,rss');p.add_argument('--warmup',action='store_true');a=p.parse_args()
    os.sched_setaffinity(0,{15})
    binary=(ROOT/a.binary).resolve();out=ROOT/'target/startup-lazy'/a.label;out.mkdir(parents=True,exist_ok=True)
    overrides=dict(x.split('=',1) for x in a.env)
    receipt={'label':a.label,'binary':str(binary),'sha256':hashlib.sha256(binary.read_bytes()).hexdigest(),'cpu':a.cpu,'date':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),'env':overrides,'load_start':os.getloadavg(),'rows':{}}
    jobs=[]
    for name in a.programs.split(','):
      for mode in a.modes.split(','):
        source=PROGRAMS[name];cache=ROOT/'target/startup-lazy/cache'/(a.cache_label or a.label)/(name+'-'+mode);cache.mkdir(parents=True,exist_ok=True,mode=0o700);os.chmod(cache,0o700)
        env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache),**overrides}
        cmd=[str(binary),'run',*(['--tiered'] if mode=='tiered' else []),str(source)]
        key=name+'-'+mode;receipt['rows'][key]={'source':str(source),'source_bytes':source.stat().st_size,'source_sha256':hashlib.sha256(source.read_bytes()).hexdigest(),'cache':str(cache),'time':[],'perf':[],'rss':[]}
        jobs.append((key,cmd,env))
        if a.warmup or not any(cache.iterdir()):
          r=spawn(cmd,env,a.cpu,log=out/(key+'.warmup.log'));receipt['rows'][key]['warmup']=r
          if r['exit']: raise RuntimeError((key,r))
          spawn(cmd,env,a.cpu)
    old_path=out/'receipt.json'
    if old_path.exists():
      old=json.loads(old_path.read_text())
      if old.get('sha256')==receipt['sha256'] and old.get('env')==overrides:
        for key,row in receipt['rows'].items():
          for kind in ('time','perf','rss'):
            if kind not in a.passes.split(','):row[kind]=old.get('rows',{}).get(key,{}).get(kind,[])
        receipt['pass_load']=old.get('pass_load',{})
    receipt.setdefault('pass_load',{})
    (out/'receipt.json').write_text(json.dumps(receipt,indent=2))
    for kind in a.passes.split(','):
      receipt['pass_load'][kind]={'start':os.getloadavg()}

      for i in range(a.reps):
        order=jobs.copy();random.Random(123+i).shuffle(order)
        for key,cmd,env in order:
          if kind=='perf': r=perf(cmd,env,a.cpu,out/(key+'.perf.tmp'))
          else:r=spawn(cmd,env,a.cpu,sample=(kind=='rss'))
          receipt['rows'][key][kind].append(r)
        receipt['load_end']=os.getloadavg();(out/'receipt.json').write_text(json.dumps(receipt,indent=2))
      receipt['pass_load'][kind]['end']=os.getloadavg();(out/'receipt.json').write_text(json.dumps(receipt,indent=2))
      print(a.label,kind,'load',os.getloadavg(),flush=True)
    for key,rows in receipt['rows'].items():
        print(key,{kind:{field:statistics.median(r[field] for r in rows[kind] if isinstance(r.get(field),(int,float))) for field in (['instructions:u','cycles:u'] if kind=='perf' else ['wall_ms','user_ms','sys_ms','minor']) if rows[kind] and isinstance(rows[kind][0].get(field),(int,float))} for kind in a.passes.split(',')})
if __name__=='__main__':main()
