#!/usr/bin/env python3
"""Freeze identical programs and measure externally observed execution milestones.

This is an independent research harness. It does not change a performance gate,
download dependencies, compile engines, or silently select engine-specific work.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import select
import selectors
import shutil
import signal
import subprocess
import sys
import time

MARK = 'MILESTONE '
STAGES = ['first_js', 'library_ready', 'first_result', 'program_done']
NATIVE = re.compile(r'^ferroscript-lazy: batch (\d+) .*native cache (hit|miss).*compiler attempts (\d+)', re.M)
DEFAULT_INPUTS = Path('/data/ferro-agents/lazy-native-cache-20261031/harness/input-manifest.json')
DEFAULT_RSSWRAP = Path('/data/ferro-agents/lazy-native-cache-20261031/harness/helpers/rsswrap')
RSSWRAP_SHA = '7e7a24d33f4ad4a8da80243331bfe84b4451422344b600d7bbc57998b974d1b1'
ROOT = Path(__file__).resolve().parent.parent


def sha(path):
    digest = hashlib.sha256()
    with Path(path).open('rb') as handle:
        for block in iter(lambda: handle.read(1024 * 1024), b''):
            digest.update(block)
    return digest.hexdigest()


def save(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_name(path.name + '.new')
    temp.write_text(json.dumps(value, indent=2) + '\n')
    temp.replace(path)


def marker(stage, value="''", extra=''):
    return ("print('MILESTONE '+JSON.stringify({stage:'" + stage +
            "',internal_ms:Date.now()-__ms_t0,value:" + value + extra + '}));\n')


ENTRY = "print('MILESTONE {\"stage\":\"first_js\",\"internal_ms\":0,\"value\":\"entry\"}');\nvar __ms_t0=Date.now();\n"


def freeze(args):
    out = args.output.resolve()
    if out.exists():
        raise RuntimeError('freeze requires a new directory; never overwrite inputs')
    prior = json.loads(args.inputs.read_text())
    sources = {r['case']: r for r in prior['inputs']}
    for r in sources.values():
        if sha(r['path']) != r['sha256']:
            raise RuntimeError('preserved source changed: ' + r['path'])
    out.mkdir(parents=True)
    records = []

    def emit(name, program, stages, scope, provenance, iterations=None):
        path = out / (name + '.js')
        path.write_text(program)
        path.chmod(0o444)
        records.append(dict(case=name, path=str(path), sha256=sha(path), bytes=path.stat().st_size,
                            stages=stages, scope=scope, iterations=iterations, provenance=provenance))

    # Preserve the previously frozen exact assembled Acorn source; replace only
    # its driver. Neither the library nor the jQuery input is edited or fetched.
    acorn = Path(sources['acorn-n4']['path']).read_text()
    split = '\nvar __bench_t1 = __bench_now();\n'
    if acorn.count(split) != 1 or 'var version = "8.19.0";' not in acorn:
        raise RuntimeError('unexpected Acorn assembly/version')
    body = acorn.split(split)[0]
    driver = marker('library_ready', "'acorn='+acorn.version+' input='+__input.length") + '''
var __first = __bench.run();
''' + marker('first_result', "'tokens='+__first.tokens.length+' comments='+__first.comments.length") + '''
var __first_digest=__bench.check(__first);
''' + marker('first_verified', '__first_digest') + '''
var __batch_start=Date.now(), __last=__first;
for(var __i=0;__i<3;__i++) __last=__bench.run();
var __digest=__bench.check(__last);
if(__digest!==__first_digest) throw new Error('repeated parse digest changed');
''' + marker('later_batch', '__digest', ',iterations:3,batch_ms:Date.now()-__batch_start') + '''
print('RESULT '+JSON.stringify({workload:'acorn-jquery',iterations:4,digest:__digest}));
''' + marker('program_done', '__digest')
    emit('acorn-jquery', ENTRY + body + '\n' + driver,
         ['first_js', 'library_ready', 'first_result', 'first_verified', 'later_batch', 'program_done'],
         'Acorn 8.19.0 parses jQuery 3.7.1 with locations/ranges/tokens/comments; first parse plus three repeats. First result precedes full AST verification.',
         sources['acorn-n4'], 4)

    for name, expression in [
        ('network', "Object.keys(spf).sort().map(function(k){return k+':'+typeof spf[k];}).join(',')"),
        ('base', "[typeof _yt_player,typeof yt,typeof yt.player,typeof yt.player.Application,typeof yt.player.Application.create].join(',')")
    ]:
        # These measure standalone initialization and API availability. They do
        # not simulate successful network/layout/video work or sustained use.
        body = Path(sources[name]['path']).read_text()
        tail = marker('library_ready', "'top-level-complete'") + 'var __digest=' + expression + ';\n'
        tail += "if(!__digest) throw new Error('empty capability digest');\n"
        tail += marker('first_result', '__digest')
        tail += "print('RESULT '+JSON.stringify({workload:'" + name + "',iterations:1,digest:__digest}));\n"
        tail += marker('program_done', '__digest')
        emit(name, ENTRY + body + '\n' + tail, STAGES,
             'Startup only: frozen inert DOM shim, top-level execution and capability check; no browser/network/layout and no later-work milestone.', sources[name], 1)

    control = ENTRY + 'function unused(x){return x+17;}\n'
    control += marker('library_ready', "'control-only'") + marker('first_result', "'ok'")
    control += "print('RESULT '+JSON.stringify({workload:'zero-request-control',iterations:0,digest:'ok'}));\n"
    control += marker('program_done', "'ok'")
    emit('zero-request-control', control, STAGES,
         'Measurement/startup control: unused deferred body, inline print markers, zero native requests; not a target-program success.', {'generated': True}, 0)
    warm = out / 'runtime-warm.js'
    warm.write_text("print('runtime warm');\n")
    warm.chmod(0o444)
    manifest = dict(schema='lazy milestones inputs v1', generated_utc=datetime.now(timezone.utc).isoformat(),
                    assembler=str(Path(__file__).resolve()), assembler_sha256=sha(__file__),
                    source_manifest=str(args.inputs.resolve()), source_manifest_sha256=sha(args.inputs),
                    records=records, runtime_warm=dict(path=str(warm), sha256=sha(warm)),
                    clock='identical Date.now work clock starts after first inline print; external monotonic receipt includes launch chain',
                    marker_flush='Ferro guest_print explicitly flushes; pinned QuickJS-ng js_print calls fflush(stdout); verified separately with print/busy-work/print probe')
    save(out / 'manifest.json', manifest)
    print(json.dumps(manifest, indent=2))


def active_builds():
    rows = []
    for p in Path('/proc').glob('[0-9]*/comm'):
        try:
            name = p.read_text().strip()
            if name in {'cargo', 'rustc', 'cc1', 'cc1plus', 'ld.lld'}:
                rows.append(dict(pid=int(p.parent.name), comm=name))
        except (OSError, ValueError):
            pass
    return rows


def footprint(cache):
    files = []
    for p in sorted(cache.rglob('*')):
        if p.is_file():
            stat = p.stat()
            files.append(dict(path=str(p.relative_to(cache)), bytes=stat.st_size,
                              allocated_bytes=stat.st_blocks * 512, sha256=sha(p)))
    return dict(logical_bytes=sum(f['bytes'] for f in files), files=files,
                note='logical contents include native aliases; allocated blocks are not unique physical/reflink disk extents or write traffic')


def environment(engine, cache):
    env = {k: v for k, v in os.environ.items() if not k.startswith('FERROSCRIPT_') and
           k not in {'LD_PRELOAD', 'MALLOC_CONF', '_RJEM_MALLOC_CONF'}}
    if engine['kind'] == 'ferro':
        cache.mkdir(parents=True, exist_ok=True, mode=0o700)
        cache.chmod(0o700)
        env.update(FERROSCRIPT_CACHE_DIR=str(cache), FERROSCRIPT_TIMINGS='0',
                   FERROSCRIPT_LOAD_TIMINGS='1', FERROSCRIPT_LAZY_STATS='1')
        if engine.get('batch_bytes') is not None:
            env['FERROSCRIPT_LAZY_BATCH_BYTES'] = str(engine['batch_bytes'])
    return env


def counters(path):
    found = {}
    if path.exists():
        for line in path.read_text().splitlines():
            f = line.split(',')
            if len(f) >= 3 and f[2] in {'instructions:u', 'cycles:u'}:
                try:
                    found[f[2].split(':')[0]] = int(f[0])
                except ValueError:
                    pass
    return found


def run_one(args, engine, case, cache, prefix, expected_native=None, validate=True, perf=True):
    prefix.parent.mkdir(parents=True, exist_ok=True)
    if prefix.with_suffix('.json').exists():
        raise RuntimeError('sample already exists: ' + str(prefix))
    if sha(engine['binary']) != engine['sha256'] or sha(case['path']) != case['sha256']:
        raise RuntimeError('immutable executable or input changed')
    busy = active_builds()
    if perf and busy and not args.allow_contended:
        raise RuntimeError('builds active; quiet window required: ' + repr(busy))
    engine_command = [engine['binary']]
    if engine['kind'] == 'ferro':
        engine_command += ['run'] + (['--lazy'] if engine['mode'] == 'lazy' else [])
    else:
        engine_command += ['--script']
    engine_command += engine.get('flags', []) + [case['path']]
    stat = prefix.with_suffix('.perf.csv')
    rss = prefix.with_suffix('.rusage')
    command = []
    if perf:
        command += ['perf', 'stat', '-x,', '-e', 'instructions:u,cycles:u', '-o', str(stat), '--']
    exec_read, exec_write = os.pipe()
    command += [str(args.rsswrap), str(rss), 'taskset', '-c', str(args.cpu),
                str(args.exec_stamp), str(exec_write)] + engine_command
    env = environment(engine, cache)
    stdout = bytearray(); stderr = bytearray(); pending = bytearray(); events = []; exec_bytes = bytearray()
    start = time.monotonic_ns()
    process = subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               start_new_session=True, pass_fds=(exec_write,))
    os.close(exec_write)
    selector = selectors.DefaultSelector()
    for stream, label in [(process.stdout, 'stdout'), (process.stderr, 'stderr')]:
        os.set_blocking(stream.fileno(), False)
        selector.register(stream, selectors.EVENT_READ, label)
    exec_stream = os.fdopen(exec_read, 'rb', buffering=0)
    os.set_blocking(exec_read, False)
    selector.register(exec_stream, selectors.EVENT_READ, 'exec')
    last_empty_ns = start
    timed_out = False
    while selector.get_map():
        if time.monotonic_ns() - start > args.timeout * 1_000_000_000:
            timed_out = True
            os.killpg(process.pid, signal.SIGKILL)
        # Poll emptiness even before the first marker. This bounds receipt
        # uncertainty without pretending that a receipt is a JS clock sample.
        if not process.stdout.closed and not pending:
            before_poll = time.monotonic_ns()
            if not select.select([process.stdout], [], [], 0)[0]:
                last_empty_ns = before_poll
        for key, _ in selector.select(0.005):
            while True:
                before_read = time.monotonic_ns()
                try:
                    block = os.read(key.fileobj.fileno(), 65536)
                except BlockingIOError:
                    if key.data == 'stdout' and not pending:
                        last_empty_ns = before_read
                    break
                received = time.monotonic_ns()
                if not block:
                    selector.unregister(key.fileobj)
                    key.fileobj.close()
                    break
                if key.data == 'stderr':
                    stderr.extend(block)
                    continue
                if key.data == 'exec':
                    exec_bytes.extend(block)
                    continue
                stdout.extend(block); pending.extend(block)
                while b'\n' in pending:
                    line, _, rest = pending.partition(b'\n'); pending = bytearray(rest)
                    text = line.decode(errors='replace')
                    if text.startswith(MARK):
                        value = json.loads(text[len(MARK):])
                        value.update(receipt_ms=(received-start)/1e6,
                                     receipt_interval_ms=[(last_empty_ns-start)/1e6, (received-start)/1e6])
                        events.append(value)
        if timed_out and process.poll() is not None and not selector.get_map():
            break
    rc = process.wait()
    exit_ns = time.monotonic_ns()
    wall = (exit_ns-start)/1e9
    selector.close()
    out = stdout.decode(errors='replace'); err = stderr.decode(errors='replace')
    prefix.with_suffix('.stdout').write_bytes(stdout); prefix.with_suffix('.stderr').write_bytes(stderr)
    usage = rss.read_text().split() if rss.exists() else []
    native = [dict(batch=int(m[1]), result=m[2], compiler_attempts=int(m[3])) for m in NATIVE.finditer(err)]
    stamp = exec_bytes.decode().strip().split()
    if len(stamp) != 2:
        raise RuntimeError('exec timestamp pipe did not survive common launcher: ' + str(prefix))
    exec_ns, engine_pid = map(int, stamp)
    for event in events:
        event['exec_to_receipt_ms'] = event['receipt_ms']-(exec_ns-start)/1e6
        event['exec_receipt_interval_ms'] = [max(0, v-(exec_ns-start)/1e6) for v in event['receipt_interval_ms']]
    results = [json.loads(line[7:]) for line in out.splitlines() if line.startswith('RESULT ')]
    record = dict(schema='lazy milestones sample v1', engine=engine, case=case['case'],
                  source_sha256=case['sha256'], command=command, pid=process.pid,
                  launch_monotonic_ns=start, exec_boundary_monotonic_ns=exec_ns, engine_pid=engine_pid,
                  common_launcher_before_exec_ms=(exec_ns-start)/1e6, exec_to_exit_receipt_ms=(exit_ns-exec_ns)/1e6,
                  wall_s=wall, exit_receipt_ms=wall*1000,
                  rc=rc, timed_out=timed_out, milestones=events, result=results[0] if len(results)==1 else None,
                  instructions=counters(stat).get('instructions'), cycles=counters(stat).get('cycles'),
                  peak_rss_mib=int(usage[0])/1024 if usage else None,
                  user_s=float(usage[1]) if usage else None, system_s=float(usage[2]) if usage else None,
                  native_events=native, native_hits=sum(n['result']=='hit' for n in native),
                  compiler_attempts=sum(n['compiler_attempts'] for n in native),
                  top_unit_mapped='lazy unit: mapped from the cache' in err,
                  active_builds_start=busy, load_average=Path('/proc/loadavg').read_text().split()[:3],
                  environment={k:v for k,v in env.items() if k.startswith('FERROSCRIPT_')},
                  logs=dict(stdout=str(prefix.with_suffix('.stdout')), stderr=str(prefix.with_suffix('.stderr'))),
                  unmarked_stdout_sha256=hashlib.sha256('\n'.join(line for line in out.splitlines()
                      if not line.startswith(MARK) and not line.startswith('RESULT ')).encode()).hexdigest(),
                  instrumentation=dict(perf=perf, timings=False, clock='controller monotonic before Popen',
                      exec_stamp_sha256=args.exec_stamp_sha256,
                      uncertainty='exec boundary precedes one short pipe write/close/execve; receipt is an upper bound on marker emission; empty-pipe→receipt interval includes scheduling/pipe/reader delay; exit includes common launcher teardown'))
    if engine['kind']=='ferro':
        record['cache_footprint']=footprint(cache)
    save(prefix.with_suffix('.json'), record)
    if rc or timed_out:
        raise RuntimeError('process failed: '+str(prefix))
    if perf and (record['instructions'] is None or record['peak_rss_mib'] is None):
        raise RuntimeError('missing perf or child-rusage evidence')
    if validate:
        if [m['stage'] for m in events] != case['stages'] or len(results)!=1:
            raise RuntimeError('missing/reordered milestones or RESULT: '+str(prefix))
        if record['result']['iterations'] != case['iterations'] or not record['result']['digest']:
            raise RuntimeError('invalid program result')
    if expected_native is not None:
        if (record['compiler_attempts'] or any(n['result']!='hit' for n in native)
                or [n['batch'] for n in native] != expected_native or not record['top_unit_mapped']):
            raise RuntimeError('not a pure learned native hit: '+str(prefix))
    return record


def engines(path):
    doc = json.loads(path.read_text())
    if not doc.get('engines'):
        raise RuntimeError('engine manifest required')
    names = set()
    for e in doc['engines']:
        if not re.fullmatch(r'[a-zA-Z0-9_-]+', e['name']) or e['name'] in names:
            raise RuntimeError('invalid/duplicate engine name')
        names.add(e['name'])
        if sha(e['binary']) != e['sha256'] or not e.get('source_commit') or not e.get('build'):
            raise RuntimeError('missing/mismatched source/build provenance')
        if e['kind'] not in {'ferro','quickjs-ng'}:
            raise RuntimeError('unsupported engine')
        if e['kind']=='quickjs-ng' and (e.get('version')!='0.16.2' or not e.get('standard_unpatched')):
            raise RuntimeError('require pinned standard QuickJS-ng0.16.2, not Bowser')
    return doc


def scope(args):
    # Enter the resource scope once, outside every measured launch. Per-trial
    # systemd RPC overhead would hide submillisecond engine startup differences.
    if os.environ.get('LAZY_MILESTONES_RESOURCE_SCOPE')=='1':
        return False
    command=['systemd-run','--user','--scope','--quiet','-p','MemoryMax='+args.memory,
             '-p','MemorySwapMax=0','env','LAZY_MILESTONES_RESOURCE_SCOPE=1',sys.executable,
             str(Path(__file__).resolve()),*sys.argv[1:]]
    raise SystemExit(subprocess.call(command))


def measure(args):
    source=json.loads(args.inputs.read_text()); ee=engines(args.engines)
    cases={c['case']:c for c in source['records']}
    selected=[cases[name] for name in args.cases]
    for c in selected:
        if sha(c['path'])!=c['sha256']:raise RuntimeError('input changed')
    plan=dict(schema='lazy milestones plan v1', engines=ee, cases=selected, states=args.states,reps=args.reps,
              cpu=args.cpu, controller_cpu=args.controller_cpu,memory=args.memory,timeout=args.timeout,
              harness_sha256=sha(__file__),input_manifest_sha256=sha(args.inputs),rsswrap_sha256=sha(args.rsswrap),
              exec_stamp=dict(path=str(args.exec_stamp),sha256=args.exec_stamp_sha256),
              qjs_cache='source parsed/compiled each fresh process; no assumed cross-process bytecode cache',
              cache_states=dict(all_empty='no application cache files',runtime_only='runtime-* artifacts only; no source/top/batches',
                                learned='population run recorded separately; new process each trial; lazy requires actual native hits/zero attempts'),
              marker_model='identical inline prints, explicit flush in both hosts; monotonic receipt bounds and Date.now work clock separate',
              limitations=['No OS cache flush.','Whole-process perf includes common rsswrap/taskset launch work; receipt clock includes perf launch.',
                           'RSS is process HWM, cache bytes logical contents, neither is guest live heap.'])
    if not args.execute:
        print(json.dumps(plan,indent=2));return
    if not 3<=args.reps<=9:raise RuntimeError('normal measurements require at least3 interleaved repetitions')
    if args.output.exists():raise RuntimeError('new output directory required')
    if sha(args.rsswrap)!=RSSWRAP_SHA or sha(args.exec_stamp)!=args.exec_stamp_sha256:raise RuntimeError('helper changed')
    scope(args);os.sched_setaffinity(0,{args.controller_cpu})
    if active_builds() and not args.allow_contended:raise RuntimeError('quiet window required')
    args.output.mkdir(parents=True);save(args.output/'plan.json',plan)
    records=[];prepared={};seeds={};identities={}
    warm=source['runtime_warm'];warmcase=dict(case='runtime-warm',path=warm['path'],sha256=warm['sha256'])
    for engine in ee['engines']:
        if engine['kind']=='ferro' and any(state in args.states for state in ['runtime_only','learned']):
            d=args.output/'setup'/engine['name']/'runtime'
            run_one(args,engine,warmcase,d/'cache',d/'warm',validate=False)
            seeds[engine['name']]=d/'cache'
    for ci,case in enumerate(selected):
        for engine in ee['engines']:
            if engine['kind']!='ferro' or 'learned' not in args.states:continue
            d=args.output/'setup'/engine['name']/case['case'];cache=d/'cache'
            cache.mkdir(parents=True)
            for p in seeds[engine['name']].rglob('*'):
                if p.is_file() and p.name.startswith('runtime-'):
                    target=cache/p.relative_to(seeds[engine['name']]);target.parent.mkdir(parents=True,exist_ok=True);shutil.copy2(p,target)
            pop=run_one(args,engine,case,cache,d/'population')
            pop.update(phase='population',state='learned',repetition=0);records.append(pop)
            prepared[engine['name'],case['case']]=(cache,list(dict.fromkeys(n['batch'] for n in pop['native_events'])))
        for state in args.states:
            for rep in range(args.reps):
                order=ee['engines'][(ci+rep)%len(ee['engines']):]+ee['engines'][:(ci+rep)%len(ee['engines'])]
                for engine in order:
                    d=args.output/'samples'/case['case']/state/engine['name']/str(rep+1)
                    expected=None;cache=d/'cache'
                    if engine['kind']=='ferro':
                        if state=='learned':
                            cache,ids=prepared[engine['name'],case['case']]
                            if engine['mode']=='lazy':expected=ids
                        elif state=='runtime_only':
                            cache.mkdir(parents=True)
                            for p in seeds[engine['name']].rglob('*'):
                                if p.is_file() and p.name.startswith('runtime-'):
                                    target=cache/p.relative_to(seeds[engine['name']]);target.parent.mkdir(parents=True,exist_ok=True);shutil.copy2(p,target)
                    r=run_one(args,engine,case,cache,d/'sample',expected_native=expected)
                    r.update(phase='trial',state=state,repetition=rep+1)
                    identity=(r['result'],r['unmarked_stdout_sha256'],[(m['stage'],m['value']) for m in r['milestones']])
                    if case['case'] in identities and identities[case['case']]!=identity:
                        save(args.output/'mismatch.json',r);raise RuntimeError('cross-engine observable output mismatch')
                    identities[case['case']]=identity;records.append(r)
                    save(args.output/'results.json',dict(plan=plan,records=records))
                    print(case['case'],state,engine['name'],rep+1,'instructions',r['instructions'],'native',r['native_hits'],r['compiler_attempts'],flush=True)


def probe(args):
    """Functional flush check only: no perf counts or benchmark conclusion."""
    ee=engines(args.engines)
    if sha(args.exec_stamp)!=args.exec_stamp_sha256 or sha(args.rsswrap)!=RSSWRAP_SHA:raise RuntimeError('helper changed')
    if args.output.exists():raise RuntimeError('new probe directory required')
    args.output.mkdir(parents=True)
    program=ENTRY+"var __until=Date.now()+250;while(Date.now()<__until){}\n"+marker('program_done',"'probe'")
    path=args.output/'flush-probe.js';path.write_text(program)
    case=dict(case='flush-probe',path=str(path.resolve()),sha256=sha(path))
    results=[]
    for e in ee['engines']:
        r=run_one(args,e,case,args.output/e['name']/'cache',args.output/e['name']/'probe',validate=False,perf=False)
        if [m['stage'] for m in r['milestones']]!=['first_js','program_done']:raise RuntimeError('probe markers missing')
        gap=r['milestones'][1]['receipt_ms']-r['milestones'][0]['receipt_ms']
        if gap<200:raise RuntimeError('stdout markers buffered/coalesced; receipt timing invalid')
        results.append(dict(engine=e,flush_gap_ms=gap,first_receipt_ms=r['milestones'][0]['receipt_ms'],
                            first_before_last=True,interpretation='functionalflushproof only; build contention permitted; not a performance sample'))
    save(args.output/'flush-proof.json',dict(results=results,script_sha256=sha(path)))
    print(json.dumps(results,indent=2))


def main():
    p=argparse.ArgumentParser(description=__doc__);sub=p.add_subparsers(dest='action',required=True)
    f=sub.add_parser('freeze');f.add_argument('--inputs',type=Path,default=DEFAULT_INPUTS);f.add_argument('--output',type=Path,required=True)
    for name in ['run','probe']:
        a=sub.add_parser(name);a.add_argument('--engines',type=Path,required=True);a.add_argument('--output',type=Path,required=True)
        a.add_argument('--rsswrap',type=Path,default=DEFAULT_RSSWRAP);a.add_argument('--cpu',type=int,default=9)
        a.add_argument('--exec-stamp',type=Path,required=True);a.add_argument('--exec-stamp-sha256',required=True)
        a.add_argument('--controller-cpu',type=int,default=0);a.add_argument('--memory',default='4G');a.add_argument('--timeout',type=int,default=900)
        a.add_argument('--allow-contended',action='store_true')
        if name=='run':
            a.add_argument('--inputs',type=Path,required=True);a.add_argument('--cases',nargs='+',default=['network','base','acorn-jquery'])
            a.add_argument('--states',nargs='+',choices=['all_empty','runtime_only','learned'],default=['learned'])
            a.add_argument('--reps',type=int,default=3);a.add_argument('--execute',action='store_true')
    args=p.parse_args()
    if args.action=='freeze':freeze(args)
    elif args.action=='probe':probe(args)
    else:measure(args)


if __name__=='__main__':main()
