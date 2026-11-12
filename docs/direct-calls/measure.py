#!/usr/bin/env python3
"""Foreground, scoped release-CLI A/B measurement; saves every run immediately.
Usage: measure.py ROOT before-binary after-binary {tiered,native,feedback,stats,counts}
A/B alternate by repetition; each binary/mode/workload has a private cache.
"""
import hashlib, json, os, pathlib, statistics, subprocess, sys, time
root = pathlib.Path(sys.argv[1]).resolve()
binaries = dict(zip(('before', 'after'), (pathlib.Path(p).resolve() for p in sys.argv[2:4])))
mode = sys.argv[4]
run_tag = os.environ.get('DIRECT_RUN_TAG', '')
run_suffix = ('-' + run_tag) if run_tag else ''
names = 'app-objects app-classes app-functional app-json app-text app-vdom app-mapset tooling-acorn tooling-prettier zoo-richards zoo-raytrace zoo-deltablue zoo-navier-stokes'.split()
if mode == 'feedback': names = ['zoo-richards', 'app-objects', 'tooling-acorn']
if os.environ.get('DIRECT_WORKLOADS'): names = os.environ['DIRECT_WORKLOADS'].split()
reps = int(os.environ.get('DIRECT_REPS', '3'))
root.mkdir(parents=True, exist_ok=True)
cache_root = pathlib.Path(os.environ.get('DIRECT_CACHE_ROOT', str(root/'cache'))).resolve()
(root/'logs').mkdir(exist_ok=True)
records = []
output = root/f'{mode}{run_suffix}.json'
info = {"mode": mode, "cache_root": str(cache_root), "binaries": {k: {"path": str(p), "sha256": hashlib.sha256(p.read_bytes()).hexdigest()} for k,p in binaries.items()}, "runs": records}
info['uptime_start'] = subprocess.check_output(['uptime'], text=True).strip()

def run(name, label, variant, tag, measure=True):
    binary = binaries[label]
    path = pathlib.Path('/data/ferro-agents/shared-bench/wl')/f'{name}.{variant}.js'
    cfg = label
    env = os.environ.copy()
    env.update(FERROSCRIPT_TIER_DETERMINISTIC='1', FERROSCRIPT_TIER_SETTLE_MS='1000')
    if mode == 'feedback':
        # Same executable, feedback off/on. Layout stays fixed to isolate
        # collection instructions; per-site memory is accounted separately.
        env.update(FERROSCRIPT_TIER_THRESHOLD='inf', FERROSCRIPT_DIRECT_CALLS='0' if label=='before' else '1')
    else:
        env['FERROSCRIPT_DIRECT_CALLS'] = '0' if label=='before' else '1'
    if mode in ('stats','counts'):
        env['FERROSCRIPT_TIER_STATS'] = '1'
    if mode == 'counts': env['FERROSCRIPT_DIRECT_CALL_STATS'] = '1'
    cache = cache_root/f'{name}-{cfg}-{mode}-{info["binaries"][label]["sha256"][:12]}'
    cache.mkdir(mode=0o700, parents=True, exist_ok=True)
    cache.chmod(0o700)
    env['FERROSCRIPT_CACHE_DIR'] = str(cache)
    log = root/'logs'/f'{mode}{run_suffix}-{name}-{label}-{tag}-{variant}.log'
    csv = log.with_suffix('.csv')
    command = [str(binary), 'run'] + ([] if mode=='native' else ['--tiered']) + [str(path)]
    command = ['taskset', '-c', '14'] + command
    if measure:
        command = ['perf', 'stat', '-x,', '-e', 'instructions:u,cycles:u', '-o', str(csv), '--'] + command
    command = ['systemd-run','--user','--scope','-q','-p','MemoryMax=8G','-p','MemorySwapMax=0','--','timeout','240'] + command
    start = time.monotonic()
    with log.open('w') as f: p = subprocess.run(command, env=env, stdout=f, stderr=subprocess.STDOUT)
    rec = dict(name=name, label=label, variant=variant, tag=tag, returncode=p.returncode, seconds=time.monotonic()-start, log=str(log))
    if measure and csv.exists():
        for line in csv.read_text().splitlines():
            fields = line.split(',')
            if len(fields)>2 and fields[2] in ('instructions:u','cycles:u'):
                rec[fields[2].split(':')[0]] = int(fields[0])
    records.append(rec)
    output.write_text(json.dumps(info, indent=2)+'\n')
    print(json.dumps(rec), flush=True)
    if p.returncode or 'error:' in log.read_text().lower():
        raise RuntimeError(log.read_text()[-4000:])

for name in names:
    # Fresh-cache run is always discarded. A second settles cache replay.
    for label in binaries:
        for variant in ('0','n'):
            run(name,label,variant,'cold',False)
            if mode not in ('stats','counts'): run(name,label,variant,'warm',False)
    for rep in range(1 if mode in ('stats','counts') else reps):
        for label in (('before','after') if rep%2==0 else ('after','before')):
            for variant in (('0','n') if rep%2==0 else ('n','0')):
                run(name,label,variant,str(rep),mode not in ('stats','counts'))
info['uptime_end'] = subprocess.check_output(['uptime'], text=True).strip()
output.write_text(json.dumps(info,indent=2)+'\n')
