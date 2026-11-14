#!/usr/bin/env python3
"""Small, portable receipts; large source/profile/log material stays in target."""
import hashlib,json,os,pathlib,platform,subprocess,time
from measure import ROOT,PROGRAMS
PROGRAMS.update({'babel':ROOT.parent.parent/'shared-bench/wl/tooling-babel-parser.0.js','terser':ROOT.parent.parent/'shared-bench/wl/tooling-terser.0.js'})
T=ROOT/'target/startup-build'
def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
def git(*args):return subprocess.check_output(['git',*args],cwd=ROOT,text=True).strip()
assert not (ROOT/'src/web_builtin_sources.json').exists()
x={'date_utc':time.strftime('%Y-%m-%dT%H:%M:%SZ',time.gmtime()),
   'branch':git('branch','--show-current'),'runtime_code':'7c6cc97c',
   'clean_main':'88555121','study_source':'7d880a17','origin_main':git('rev-parse','origin/main'),
   'forbidden_file_absent':True,'no_push_or_stash':True,
   'host':{'kernel':platform.release(),'cpu_model':next(line.split(':',1)[1].strip() for line in open('/proc/cpuinfo') if line.startswith('model name')),'logical_cpus':os.cpu_count(),
           'perf_paranoid':pathlib.Path('/proc/sys/kernel/perf_event_paranoid').read_text().strip(),'kptr_restrict':pathlib.Path('/proc/sys/kernel/kptr_restrict').read_text().strip()},
   'cli_release_command':'scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript',
   'binaries':{},'inputs':{},'cohorts':{},'checks':{},'log_sha256':{}}
for name in ['baseline','final3','startup_identity3']:
 p=T/'bin'/name;x['binaries'][name]={'sha256':sha(p),'bytes':p.stat().st_size}
for name in ['empty','page','acorn','babel','terser']:
 p=PROGRAMS[name];x['inputs'][name]={'path':str(p),'bytes':p.stat().st_size,'sha256':sha(p)}
for label in ['final3','final3-native','identity3']:
 r=json.load(open(T/label/'receipt.json'));first=next(iter(r['rows'].values()))
 w=r['timed_windows'];good=[v for v in w if v['accepted']]
 x['cohorts'][label]={'raw_receipt':str(T/label/'receipt.json'),'binary_sha256':r['binary_sha256'],'cpu':r['cpu'],
   'samples_per_arm':{k:len(first[k])for k in ['time','perf','rss']},'pass_loads':r['loads'],
   'quiet':{'accepted':len(good),'rejected':len(w)-len(good),'host_busy_percent':[min(v['host_busy_percent']for v in good),max(v['host_busy_percent']for v in good)],'load_1m':[min(v['load'][0]for v in w),max(v['load'][0]for v in w)]}}
for line in (T/'checks-final/status.tsv').read_text().splitlines():
 name,status=line.split('\t');x['checks'][name]=int(status)
assert all(v==0 for v in x['checks'].values())
for p in sorted((T/'checks-final').glob('*.log')):x['log_sha256'][str(p.relative_to(ROOT))]=sha(p)
for name in ['stack-accounting.log','part1-eager-control.log','part1-promotion.log','built-verification-final.log','exit-checks3-final.log','agents-final.log','sync.log']:
 p=T/name
 if p.exists():x['log_sha256'][str(p.relative_to(ROOT))]=sha(p)
x['sync_output']=(T/'sync.log').read_text()
x['scope_limits']={'build':'4G','test':'8G','swap':'0','timeout':'3000s','kill_after':'30s'}
x['controls']={'encoded':'FERROSCRIPT_ENCODED_DESCRIPTORS=0','cli_full_teardown':'FERROSCRIPT_RUN_FAST_EXIT=0','identity_full_hash':'FERROSCRIPT_SOURCE_IDENTITY=0'}
x['profile_limits']={'kernel_cycles':'sampled estimates; final-exit tail unresolved; CPU-wide events denied','fault_addresses':'sampled period 257 including kernel-origin faults; not an exact census','rss':'separate sampled per-process peaks, lower bounds','cold_files':'not rerun in production follow-up'}
(ROOT/'docs/startup-lazy/built-manifest.json').write_text(json.dumps(x,indent=2)+'\n')
