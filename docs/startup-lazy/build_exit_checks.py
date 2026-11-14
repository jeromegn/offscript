#!/usr/bin/env python3
"""Release-CLI signal, timeout, allocator hook and perf-map checks."""
import json,os,pathlib,selectors,signal,subprocess,shutil
from measure import ROOT
out=ROOT/'target/startup-build/exit-checks';out.mkdir(exist_ok=True);binary=ROOT/'target/startup-build/bin/final3';cache=ROOT/'target/startup-build/cache/exit-checks';cache.mkdir(mode=0o700,parents=True,exist_ok=True)
source=out/'loop.js';source.write_text("console.log('signal ready'); while(true){}\n");result={}
for fast in ['0','1']:
 env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache),'FERROSCRIPT_RUN_FAST_EXIT':fast}
 cmd=['taskset','-c','12',str(binary),'run','--tiered',str(source)]
 p=subprocess.Popen(cmd,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
 sel=selectors.DefaultSelector();sel.register(p.stdout,selectors.EVENT_READ)
 if not sel.select(180):p.kill();raise RuntimeError('loop did not start')
 first=p.stdout.readline();assert first==b'signal ready\n',first;os.kill(p.pid,signal.SIGINT);stdout,stderr=p.communicate(timeout=15);assert p.returncode==-signal.SIGINT
 result['interrupt-'+fast]={'status':p.returncode,'stdout':(first+stdout).decode(),'stderr':stderr.decode()}
 r=subprocess.run(['timeout','--kill-after=5s','1s',*cmd],env=env,capture_output=True);assert r.returncode==124
 result['timeout-'+fast]={'status':r.returncode,'stdout':r.stdout.decode(),'stderr':r.stderr.decode()}
short=out/'short.js';short.write_text("console.log('exit hooks ok');\n")
for fast in ['0','1']:
 env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(cache),'FERROSCRIPT_RUN_FAST_EXIT':fast,'_RJEM_MALLOC_CONF':'stats_print:true','FERROSCRIPT_PERF_MAP':'1'}
 # Discard a cold compile, then compare warm profile publication.
 warm=subprocess.Popen(['taskset','-c','12',str(binary),'run','--tiered',str(short)],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL);assert warm.wait(timeout=180)==0
 (pathlib.Path('/tmp')/f'perf-{warm.pid}.map').unlink(missing_ok=True)
 p=subprocess.Popen(['taskset','-c','12',str(binary),'run','--tiered',str(short)],env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE);stdout,stderr=p.communicate(timeout=180)
 assert p.returncode==0 and stdout==b'exit hooks ok\n';assert b'Begin jemalloc statistics' in stderr and b'End jemalloc statistics' in stderr
 (out/f'stats-{fast}.log').write_bytes(stderr);mapping=pathlib.Path('/tmp')/f'perf-{p.pid}.map';text=mapping.read_text();assert 'fs_runtime_start' in text
 shutil.copy2(mapping,out/f'perf-{fast}.map');mapping.unlink()
 result['hooks-'+fast]={'status':p.returncode,'stdout':stdout.decode(),'stats_complete':True,'perf_map_entries':len(text.splitlines())}
# A library caller must fully release even with the CLI environment enabled.
library=ROOT/'target/startup-build/bin/startup_identity3'
env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(ROOT/'target/startup-build/cache/identity3/empty'),'FERROSCRIPT_RUN_FAST_EXIT':'1','FERROSCRIPT_LOAD_CPU':'1'}
r=subprocess.run(['taskset','-c','12',str(library),str(ROOT/'docs/startup-lazy/empty.js')],env=env,capture_output=True,timeout=180)
assert r.returncode==0 and b'stores released' in r.stderr and b'stores retained' not in r.stderr
(out/'library-fast-env.log').write_bytes(r.stderr)
result['library-fast-env']={'status':r.returncode,'stores_released':True}
(ROOT/'docs/startup-lazy/built-exit-checks.json').write_text(json.dumps(result,indent=2));print(result)
