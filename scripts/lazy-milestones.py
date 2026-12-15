#!/usr/bin/env python3
"""Freeze identical programs and measure externally observed execution milestones.

This is an independent research harness. It does not change a performance gate,
download dependencies, compile engines, or silently select engine-specific work.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import importlib.util
import json
import math
import os
from pathlib import Path
import re
import select
import selectors
import shutil
import signal
import statistics
import subprocess
import sys
import time

MARK = 'MILESTONE '
STAGES = ['first_js', 'library_ready', 'first_result', 'program_done']
NATIVE = re.compile(r'^offscript-lazy: batch (\d+) .*native cache (hit|miss).*compiler attempts (\d+)', re.M)
REQUEST = re.compile(r'^offscript-lazy-state: store (\d+) program (\S+) batch (\d+) data (\d+) table (\d+) native (\S+)', re.M)
RSSWRAP_SHA = '7e7a24d33f4ad4a8da80243331bfe84b4451422344b600d7bbc57998b974d1b1'
ROOT = Path(__file__).resolve().parent.parent
# Shared bench inputs, probes and tools; override with $OFFSCRIPT_AGENT_ROOT.
AGENT_ROOT = Path(os.environ.get('OFFSCRIPT_AGENT_ROOT') or '/data/ferro-agents')
DEFAULT_INPUTS = AGENT_ROOT / 'lazy-native-cache-20261031/harness/input-manifest.json'
DEFAULT_RSSWRAP = AGENT_ROOT / 'lazy-native-cache-20261031/harness/helpers/rsswrap'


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
    fixture = None
    if args.host_normalization:
        assets=ROOT/'bench/milestones'
        global_info=json.loads((assets/'fixture-globals.json').read_text())
        shim=args.fixture_shim.read_text()
        if sha(args.fixture_shim)!=global_info['source_sha256']:
            raise RuntimeError('fixture shim differs from audited source')
        def asset(name):
            return (assets/name).read_text().replace('__FIXTURE_GLOBAL_NAMES__',json.dumps(global_info['globals'])).replace(
                '__FIXTURE_EXPECTED_TYPES__',json.dumps(global_info['expected_types'])).replace(
                '__FIXTURE_EXPECTED_LENGTHS__',json.dumps(global_info['expected_lengths']))
        normalize=asset('fixture-normalize.js');checks=asset('fixture-assert.js')
        audit=out/'fixture-audit.js'
        audit.write_text(ENTRY+normalize+shim+'\n'+checks+asset('fixture-audit.js'))
        audit.chmod(0o444)
        fixture=dict(path=str(audit),sha256=sha(audit),globals=global_info['globals'],
                     shim_sha256=sha(args.fixture_shim),assets={p.name:sha(p) for p in assets.glob('fixture-*')},
                     scope='95 promisedglobals; own-enumerable graph/function arity/prototypes/aliases audit; not exhaustive host equivalence')

    def emit(name, program, stages, scope, provenance, iterations=None):
        path = out / (name + '.js')
        path.write_text(program)
        path.chmod(0o444)
        records.append(dict(case=name, path=str(path), sha256=sha(path), bytes=path.stat().st_size,
                            stages=stages, scope=scope, iterations=iterations, provenance=provenance,
                            native_request_expectation='zero' if name=='zero-request-control' else 'positive'))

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
        stages=STAGES
        if args.host_normalization:
            if not body.startswith(shim):raise RuntimeError('frozen browser source has a different shim prefix')
            body=normalize+shim+'\n'+checks+marker('host_ready',"'fixture-v3-verified'")+body[len(shim):]
            stages=['first_js','host_ready','library_ready','first_result','program_done']
        tail = marker('library_ready', "'top-level-complete'") + 'var __digest=' + expression + ';\n'
        tail += "if(!__digest) throw new Error('empty capability digest');\n"
        tail += marker('first_result', '__digest')
        tail += "print('RESULT '+JSON.stringify({workload:'" + name + "',iterations:1,digest:__digest}));\n"
        tail += marker('program_done', '__digest')
        emit(name, ENTRY + body + '\n' + tail, stages,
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
                    fixture_audit=fixture,source_version='v3-host-normalized' if args.host_normalization else 'v2',
                    clock='identical Date.now work clock starts after first inline print; external monotonic receipt includes launch chain',
                    marker_flush='source expectation: both hosts explicitly flush; functional print/busy-work/print verification pending and must be linked before measured acceptance')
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


def seed_runtime(source, cache):
    """Preserve FileStore's private-directory/file ownership-mode contract."""
    cache.mkdir(parents=True, exist_ok=True, mode=0o700)
    cache.chmod(0o700)
    for p in source.rglob('*'):
        if p.is_file() and p.name.startswith('runtime-'):
            target=cache/p.relative_to(source)
            target.parent.mkdir(parents=True,exist_ok=True,mode=0o700)
            target.parent.chmod(0o700)
            shutil.copy2(p,target)
            if target.stat().st_mode & 0o777 != 0o600 or sha(target)!=sha(p):
                raise RuntimeError('runtime seed copy violated private-cache contract')


def environment(engine, cache):
    env = {k: v for k, v in os.environ.items() if not k.startswith('OFFSCRIPT_') and
           k not in {'LD_PRELOAD', 'MALLOC_CONF', '_RJEM_MALLOC_CONF'}}
    if engine['kind'] == 'offscript':
        cache.mkdir(parents=True, exist_ok=True, mode=0o700)
        cache.chmod(0o700)
        env.update(OFFSCRIPT_CACHE_DIR=str(cache), OFFSCRIPT_TIMINGS='0',
                   OFFSCRIPT_LOAD_TIMINGS='1', OFFSCRIPT_LAZY_STATS='1')
        if engine.get('batch_bytes') is not None:
            env['OFFSCRIPT_LAZY_BATCH_BYTES'] = str(engine['batch_bytes'])
        if engine.get('lazy_tier') is not None:
            env['OFFSCRIPT_LAZY_TIER'] = engine['lazy_tier']
        if engine.get('bootstrap_tier') is not None:
            env['OFFSCRIPT_LAZY_BOOTSTRAP_TIER'] = engine['bootstrap_tier']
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


def classic_controller(engine):
    """Load the hash-pinned metadata validator; never launch its engine CLI."""
    identity=engine['classic_controller']
    if sha(identity['path'])!=identity['sha256']:
        raise RuntimeError('classic metadata validator changed')
    spec=importlib.util.spec_from_file_location('milestone_classic_control',identity['path'])
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    build=module.validate_build(engine['build']['provenance'])
    if build['binary']!=engine['binary'] or build['sha256']!=engine['sha256']:
        raise RuntimeError('classic build does not identify the requested executable')
    return module,build


def classic_command(engine,case):
    """All hashing/manifest checks precede the per-process clock."""
    control,build=classic_controller(engine)
    proof=dict(mode=engine['mode'],classic=True,
               top_level_source_compiles=0 if engine['mode']=='bytecode' else 1,
               source_bytes=Path(case['path']).stat().st_size,payload_bytes=0,
               source_sha256=case['sha256'],build_id=build['build_id'],filename=case['path'])
    command=[engine['binary'],'source',case['sha256'],case['path']]
    artifact=None
    if engine['mode']=='bytecode':
        identity=engine['artifacts'].get(case['path'])
        if not identity or sha(identity['path'])!=identity['sha256']:
            raise RuntimeError('missing/changed classic artifact manifest')
        doc=control.load(identity['path']);plan=doc['prepare']
        if (doc['schema']!='qjs-classic-artifact-v1' or sha(doc['plan'])!=doc['plan_sha256'] or
            control.load(doc['plan'])!=plan or plan['filename']!=case['path'] or
            plan['source_sha256']!=case['sha256'] or plan['source_bytes']!=proof['source_bytes'] or
            plan['build']!=engine['build']['provenance'] or sha(plan['build'])!=plan['build_sha256'] or
            plan['build_id']!=build['build_id'] or plan['script_args'] or os.getcwd()!=plan['cwd']):
            raise RuntimeError('classic artifact source/build/filename/cwd identity mismatch')
        artifact=control.inspect_artifact(plan['artifact'],case['path'],case['sha256'],build['build_id'])
        command=[engine['binary'],'bytecode',case['sha256'],plan['artifact'],case['path']]
        if (artifact!=doc['artifact'] or plan['bytecode_command']!=command or
            plan['source_command']!=[engine['binary'],'source',case['sha256'],case['path']]):
            raise RuntimeError('classic artifact corruption or command mismatch')
        proof['payload_bytes']=artifact['payload_bytes']
        artifact=dict(manifest=identity,artifact_path=plan['artifact'],**artifact)
    return command,proof,artifact


def cache_identities(files):
    return [{k:f[k] for k in ['path','bytes','sha256']} for f in files]


def cold_cache_files(cache, state, seed_files=None):
    files=footprint(cache)['files'] if cache.exists() else []
    if state=='all_empty':
        if files:raise RuntimeError('all-empty trial cache contains files')
    elif state=='runtime_only':
        if (not files or any(not Path(f['path']).name.startswith('runtime-') for f in files) or
            not any(f['path'].endswith('.manifest') for f in files) or
            not any(f['path'].endswith('.cwasm') for f in files) or
            not seed_files or cache_identities(files)!=cache_identities(seed_files)):
            raise RuntimeError('runtime-only cache must contain only native runtime artifacts/manifest')
    else:raise RuntimeError('unknown cold cache state')
    return files


def validate_cold_result(record, expected_batches):
    if (not record['source_compiler_ran'] or not record['program_native_phase'] or
        record['top_unit_mapped'] or record['eager_native_mapped']):
        raise RuntimeError('source-cold trial did not prove source compilation without cached top unit')
    if record['environment'].get('OFFSCRIPT_LAZY_NATIVE_CACHE')!='1':
        raise RuntimeError('cold trial requires native cache publication enabled')
    native=record['native_events']
    if (len(native)!=expected_batches or record['native_hits'] or
        record['compiler_attempts']!=sum(n['compiler_attempts'] for n in native) or
        any(n['result']!='miss' or n['compiler_attempts']<1 for n in native)):
        raise RuntimeError('source-cold trial did not prove the expected native misses/compile attempts')


def run_one(args, engine, case, cache, prefix, expected_native=None, expected_eager=False, validate=True, perf=True,
            cold_state=None, cold_native_batches=0, cold_seed_files=None):
    prefix.parent.mkdir(parents=True, exist_ok=True)
    if prefix.with_suffix('.json').exists():
        raise RuntimeError('sample already exists: ' + str(prefix))
    if sha(engine['binary']) != engine['sha256'] or sha(case['path']) != case['sha256']:
        raise RuntimeError('immutable executable or input changed')
    initial_cold_files=None
    if cold_state:
        if engine['kind']!='offscript':raise RuntimeError('application cache state applies only to Offscript')
        try:initial_cold_files=cold_cache_files(cache,cold_state,cold_seed_files)
        except RuntimeError as error:
            save(prefix.with_suffix('.cold-preflight.json'),dict(state=cold_state,error=str(error),
                 files=footprint(cache)['files'] if cache.exists() else []))
            raise
    busy = active_builds()
    if perf and busy and not args.allow_contended:
        raise RuntimeError('builds active; quiet window required: ' + repr(busy))
    classic_expected=classic_artifact=None
    if engine['kind']=='quickjs-classic':
        engine_command,classic_expected,classic_artifact=classic_command(engine,case)
    else:
        engine_command = [engine['binary']]
        if engine['kind'] == 'offscript':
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
    if cold_state:env['OFFSCRIPT_LAZY_NATIVE_CACHE']='1'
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
    timed_out = False; marker_errors = []; drain_deadline = None
    stream_error = None
    try:
        while selector.get_map() or process.poll() is None:
            if not timed_out and time.monotonic_ns() - start > args.timeout * 1_000_000_000:
                timed_out = True
                drain_deadline = time.monotonic_ns()+1_000_000_000
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            if drain_deadline and time.monotonic_ns()>=drain_deadline:
                stream_error='post-kill pipe drain exceeded1s'
                break
            # Poll emptiness even before the first marker. This bounds receipt
            # uncertainty without pretending that a receipt is a JS clock sample.
            if not process.stdout.closed and not pending:
                before_poll = time.monotonic_ns()
                if not select.select([process.stdout], [], [], 0)[0]:
                    last_empty_ns = before_poll
            for key, _ in selector.select(0.005):
                while True:
                    before_read = time.monotonic_ns()
                    if ((not timed_out and before_read-start>args.timeout*1_000_000_000)
                            or (drain_deadline and before_read>=drain_deadline)):
                        break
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
                            try:
                                value = json.loads(text[len(MARK):])
                                if not isinstance(value, dict):raise ValueError('marker is not an object')
                            except (ValueError, json.JSONDecodeError) as error:
                                marker_errors.append(str(error))
                                continue
                            value.update(receipt_ms=(received-start)/1e6,
                                         receipt_interval_ms=[(last_empty_ns-start)/1e6, (received-start)/1e6])
                            events.append(value)
            if timed_out and process.poll() is not None and not selector.get_map():
                break
    except BaseException as error:
        stream_error = repr(error)
    finally:
        if stream_error or timed_out or process.poll() is None:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            stream_error = (stream_error or '') + ' process did not reap within5s after kill'
        for key in list(selector.get_map().values()):
            key.fileobj.close()
        selector.close()
    rc = process.returncode if process.returncode is not None else -999
    exit_ns = time.monotonic_ns()
    wall = (exit_ns-start)/1e9
    selector.close()
    out = stdout.decode(errors='replace'); err = stderr.decode(errors='replace')
    prefix.with_suffix('.stdout').write_bytes(stdout); prefix.with_suffix('.stderr').write_bytes(stderr)
    usage = rss.read_text().split() if rss.exists() else []
    native = [dict(batch=int(m[1]), result=m[2], compiler_attempts=int(m[3])) for m in NATIVE.finditer(err)]
    requests = [dict(store=int(m[1]), program=m[2], batch=int(m[3]), data=int(m[4]), table=int(m[5]))
                for m in REQUEST.finditer(err)]
    stamp = exec_bytes.decode().strip().split()
    exec_ns = engine_pid = None
    try:
        if len(stamp)!=2:raise ValueError('missing exec timestamp')
        exec_ns,engine_pid=map(int,stamp)
        if not start<=exec_ns<=exit_ns or engine_pid<=0:raise ValueError('invalid exec timestamp')
    except ValueError as error:
        stream_error=(stream_error or '')+' '+str(error);exec_ns=engine_pid=None
    for event in events:
        event['exec_to_receipt_ms'] = event['receipt_ms']-(exec_ns-start)/1e6 if exec_ns else None
        event['exec_receipt_interval_ms'] = [max(0, v-(exec_ns-start)/1e6) for v in event['receipt_interval_ms']] if exec_ns else None
    results=[]
    for line in out.splitlines():
        if line.startswith('RESULT '):
            try:results.append(json.loads(line[7:]))
            except ValueError as error:marker_errors.append('invalid RESULT: '+str(error))
    classic_proofs=[]
    for line in err.splitlines():
        if line.startswith('QJS_CLASSIC '):
            try:classic_proofs.append(json.loads(line[len('QJS_CLASSIC '):]))
            except ValueError as error:marker_errors.append('invalid classic proof: '+str(error))
    record = dict(schema='lazy milestones sample v1', engine=engine, case=case['case'],
                  source_sha256=case['sha256'], command=command, cwd=os.getcwd(),pid=process.pid,
                  launch_monotonic_ns=start, exec_boundary_monotonic_ns=exec_ns, engine_pid=engine_pid,
                  common_launcher_before_exec_ms=(exec_ns-start)/1e6 if exec_ns else None,
                  exec_to_exit_receipt_ms=(exit_ns-exec_ns)/1e6 if exec_ns else None,
                  wall_s=wall, exit_receipt_ms=wall*1000,
                  rc=rc, timed_out=timed_out, milestones=events, result=results[0] if len(results)==1 else None,
                  marker_errors=marker_errors,stream_error=stream_error,
                  instructions=counters(stat).get('instructions'), cycles=counters(stat).get('cycles'),
                  peak_rss_mib=int(usage[0])/1024 if usage else None,
                  user_s=float(usage[1]) if usage else None, system_s=float(usage[2]) if usage else None,
                  native_events=native,native_requests=requests,native_hits=sum(n['result']=='hit' for n in native),
                  compiler_attempts=sum(n['compiler_attempts'] for n in native),
                  top_unit_mapped='lazy unit: mapped from the cache' in err,
                  eager_native_mapped=bool(re.search(r'^offscript-load program native\s',err,re.M)) and
                      not bool(re.search(r'^offscript-load offscript\s',err,re.M)),
                  source_compiler_ran=bool(re.search(r'^offscript-load offscript\s',err,re.M)),
                  program_native_phase=bool(re.search(r'^offscript-load program native\s',err,re.M)),
                  active_builds_start=busy, load_average=Path('/proc/loadavg').read_text().split()[:3],
                  environment={k:v for k,v in env.items() if k.startswith('OFFSCRIPT_')},
                  logs=dict(stdout=str(prefix.with_suffix('.stdout')), stderr=str(prefix.with_suffix('.stderr'))),
                  unmarked_stdout_sha256=hashlib.sha256('\n'.join(line for line in out.splitlines()
                      if not line.startswith(MARK) and not line.startswith('RESULT ')).encode()).hexdigest(),
                  instrumentation=dict(perf=perf, timings=False, clock='controller monotonic before Popen',
                      exec_stamp_sha256=args.exec_stamp_sha256,
                      uncertainty='exec boundary precedes one short pipe write/close/execve; receipt is an upper bound on marker emission; empty-pipe→receipt interval includes scheduling/pipe/reader delay; exit includes common launcher teardown'))
    if classic_expected is not None:
        record['qjs_classic']=dict(proofs=classic_proofs,expected=classic_expected,artifact=classic_artifact,
            policy='known artifact: full SHA preflight outside launch; no source reopen' if classic_artifact else 'helper source per process')
    if engine['kind']=='offscript':
        record['cache_footprint']=footprint(cache)
    if cold_state:
        record['cold_expectation']=dict(state=cold_state,initial_files=initial_cold_files,
                                       expected_native_batches=cold_native_batches)
    save(prefix.with_suffix('.json'), record)
    if rc or timed_out or stream_error:
        raise RuntimeError('process failed: '+str(prefix))
    if classic_expected is not None and classic_proofs!=[classic_expected]:
        raise RuntimeError('missing/mismatched classic compilation/load proof: '+str(prefix))
    if perf and (record['instructions'] is None or record['cycles'] is None or record['peak_rss_mib'] is None):
        raise RuntimeError('missing perf or child-rusage evidence')
    if validate:
        if marker_errors or [m.get('stage') for m in events] != case['stages'] or len(results)!=1:
            raise RuntimeError('missing/reordered milestones or RESULT: '+str(prefix))
        if any(not isinstance(m.get('internal_ms'), (int,float)) or not math.isfinite(m['internal_ms'])
               or m['internal_ms']<0 for m in events):
            raise RuntimeError('invalid internal work clock')
        if record['result']['iterations'] != case['iterations'] or not record['result']['digest']:
            raise RuntimeError('invalid program result')
        if engine['kind']=='offscript' and engine['mode']=='lazy':
            # Adjacent repeated states are retries within one batch request.
            state_batches=[]
            for request in requests:
                if not state_batches or request['batch']!=state_batches[-1]:state_batches.append(request['batch'])
            if state_batches!=[n['batch'] for n in native]:
                raise RuntimeError('native stats do not reconcile with batch request trace')
            expectation=case['native_request_expectation']
            if (expectation=='positive' and not native) or (expectation=='zero' and native):
                raise RuntimeError('unexpected/vacuous native request coverage')
    if expected_native is not None:
        if (record['compiler_attempts'] or any(n['result']!='hit' for n in native)
                or [n['batch'] for n in native] != expected_native or not record['top_unit_mapped']):
            raise RuntimeError('not a pure learned native hit: '+str(prefix))
        if len(requests)!=len(native):raise RuntimeError('learned native requests must match hit events exactly')
    if expected_eager and not record['eager_native_mapped']:
        raise RuntimeError('eager learned visit did not prove native mapping without source compilation')
    if cold_state:validate_cold_result(record,cold_native_batches)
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
        if sha(e['binary']) != e['sha256'] or not e.get('source_commit') or not isinstance(e.get('build'),dict):
            raise RuntimeError('missing/mismatched source/build provenance')
        if e['kind'] not in {'offscript','quickjs-ng','quickjs-classic'}:
            raise RuntimeError('unsupported engine')
        if e.get('flags', []):
            raise RuntimeError('main comparison requires empty extra flags; no hidden preloads or alternate work')
        if e['kind']=='offscript' and (e.get('mode') not in {'eager','lazy'} or
                                  (e.get('batch_bytes') is not None and e['batch_bytes']<=0)):
            raise RuntimeError('invalid Offscript mode/batch size')
        if e.get('lazy_tier') is not None and not (e['kind']=='offscript' and e.get('mode')=='lazy'
                                                  and e['lazy_tier'] in {'quick','full'}):
            raise RuntimeError('lazy_tier must be quick/full on a named Offscript lazy configuration')
        if e.get('bootstrap_tier') is not None and not (e['kind']=='offscript' and e.get('mode')=='lazy'
                                                       and e['bootstrap_tier'] in {'quick','full'}):
            raise RuntimeError('bootstrap_tier must be quick/full on a named Offscript lazy configuration')
        proof_path=Path(e['build']['provenance']);proof=json.loads(proof_path.read_text())
        if proof.get('sha256')!=e['sha256']:raise RuntimeError('engine build attestation hash mismatch')
        e['build']['provenance_sha256']=sha(proof_path)
        if e['kind']=='offscript' and (e['build'].get('profile')!='release' or proof.get('profile')!='release'):
            raise RuntimeError('normal comparison requires an attested release Offscript executable')
        if e['kind']=='quickjs-ng' and (e.get('version')!='0.16.2' or not e.get('standard_unpatched')):
            raise RuntimeError('require pinned standard QuickJS-ng 0.16.2, not a patched build')
        if e['kind']=='quickjs-classic':
            if (e.get('version')!='0.16.2' or e.get('source_commit')!='be7aaa16bbe96f785db3d92980817d71594343e0' or
                not e.get('standard_unpatched') or e.get('mode') not in {'source','bytecode'} or
                (e['mode']=='bytecode' and not e.get('artifacts'))):
                raise RuntimeError('require explicit pinned classic source/known-bytecode configuration')
            classic_controller(e)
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


def resource_scope(args):
    relative = next(line.split(':',2)[2] for line in Path('/proc/self/cgroup').read_text().splitlines()
                    if line.startswith('0::'))
    path = Path('/sys/fs/cgroup') / relative.lstrip('/')
    maximum = (path/'memory.max').read_text().strip()
    swap = (path/'memory.swap.max').read_text().strip()
    if maximum=='max' or swap!='0':
        raise RuntimeError('controller must be in a bounded memory scope with swap disabled')
    return dict(cgroup=relative,memory_max_bytes=int(maximum),memory_swap_max_bytes=int(swap),
                requested=args.memory,scope='one controller/serial-child scope established before all trial clocks')


def measure(args):
    source=json.loads(args.inputs.read_text()); ee=engines(args.engines)
    cases={c['case']:c for c in source['records']}
    selected=[cases[name] for name in args.cases]
    if any(e['kind']=='quickjs-classic' and e['mode']=='bytecode' for e in ee['engines']) and args.states!=['learned']:
        raise RuntimeError('prepared classic bytecode is a learned artifact control, not a cold source visit')
    for c in selected:
        if sha(c['path'])!=c['sha256']:raise RuntimeError('input changed')
        if c['native_request_expectation']!=('zero' if c['case']=='zero-request-control' else 'positive'):
            raise RuntimeError('only the named zero-request control may accept zero native requests')
    flush=json.loads(args.flush_proof.read_text());functional=json.loads(args.functional_proof.read_text())
    if flush.get('exec_stamp_sha256')!=args.exec_stamp_sha256 or functional.get('benchmark') is not False:
        raise RuntimeError('functional/flush proof required before normal measurement')
    if functional['input_manifest_sha256']!=sha(args.inputs):raise RuntimeError('functional proof belongs to different inputs')
    if source.get('fixture_audit') and functional.get('fixture_audit',{}).get('source_sha256')!=source['fixture_audit']['sha256']:
        raise RuntimeError('normalized fixture has no matching full graph audit proof')
    proved_engines={e['name']:e for e in functional['engines']['engines']}
    for engine in ee['engines']:
        if engine!=proved_engines.get(engine['name']):raise RuntimeError('engine/configuration not functionally verified')
        if source.get('fixture_audit'):
            audit_rows=functional['fixture_audit'].get('engines',[])
            if not any(r['engine']==engine['name'] for r in audit_rows) or len({r['sha256'] for r in audit_rows})!=1:
                raise RuntimeError('fixture graph audit incomplete or inconsistent across engines')
        if not any(r['engine']==engine and r['first_before_last'] for r in flush['results']):
            raise RuntimeError('engine has no matching flush proof')
        for case in selected:
            rows=[r for r in functional['records'] if r['case']==case['case'] and r['engine']==engine['name']]
            if len(rows)!=1 or rows[0]['source_sha256']!=case['sha256']:raise RuntimeError('case not functionally verified')
    plan=dict(schema='lazy milestones plan v1', engines=ee, cases=selected, states=args.states,reps=args.reps,
              exploratory=args.exploratory,
              cpu=args.cpu, controller_cpu=args.controller_cpu,memory=args.memory,timeout=args.timeout,cwd=os.getcwd(),
              harness_sha256=sha(__file__),input_manifest_sha256=sha(args.inputs),rsswrap_sha256=sha(args.rsswrap),
              flush_proof=dict(path=str(args.flush_proof),sha256=sha(args.flush_proof)),
              functional_proof=dict(path=str(args.functional_proof),sha256=sha(args.functional_proof)),
              exec_stamp=dict(path=str(args.exec_stamp),sha256=args.exec_stamp_sha256),
              qjs_cache='source parsed/compiled each fresh process; no assumed cross-process bytecode cache',
              supplementary_qjs_classic='explicit source-shell or known classic bytecode artifact; preparation separate; full SHA preflight outside clocks; no source reopening on artifact loads',
              cache_states=dict(all_empty='no application cache files',runtime_only='runtime-* artifacts only; no source/top/batches',
                                learned='population run recorded separately; new process each trial; lazy requires actual native hits/zero attempts'),
              marker_model='identical inline prints, explicit flush in both hosts; monotonic receipt bounds and Date.now work clock separate',
              limitations=['No OS cache flush.','Whole-process perf includes common rsswrap/taskset launch work; receipt clock includes perf launch.',
                           'RSS is process HWM, cache bytes logical contents, neither is guest live heap.'])
    if not args.execute:
        print(json.dumps(plan,indent=2));return
    if not (3<=args.reps<=9 or (args.exploratory and args.reps==1)):
        raise RuntimeError('use3–9 repetitions, or explicit --exploratory --reps1 for screening only')
    if args.exploratory and args.reps!=1:raise RuntimeError('exploratory screening is a single observation')
    if args.cpu==args.controller_cpu or args.cpu in {2,3,18,19} or args.controller_cpu in {2,3,18,19}:
        raise RuntimeError('use separate controller/engine CPUs outside the reserved gate cores')
    if args.output.exists():raise RuntimeError('new output directory required')
    if sha(args.rsswrap)!=RSSWRAP_SHA or sha(args.exec_stamp)!=args.exec_stamp_sha256:raise RuntimeError('helper changed')
    scope(args);os.sched_setaffinity(0,{args.controller_cpu});plan['resource_scope']=resource_scope(args)
    if active_builds() and not args.allow_contended:raise RuntimeError('quiet window required')
    args.output.mkdir(parents=True);save(args.output/'plan.json',plan)
    records=[];prepared={};seeds={};seed_proofs={};identities={}
    warm=source['runtime_warm'];warmcase=dict(case='runtime-warm',path=warm['path'],sha256=warm['sha256'])
    for engine in ee['engines']:
        if engine['kind']=='offscript' and any(state in args.states for state in ['runtime_only','learned']):
            d=args.output/'setup'/engine['name']/'runtime'
            run_one(args,engine,warmcase,d/'cache',d/'warm',validate=False)
            seeds[engine['name']]=d/'cache'
            seed_proofs[engine['name']]=dict(source_cache=str(d/'cache'),warm_record=str(d/'warm.json'),
                warm_record_sha256=sha(d/'warm.json'),files=[f for f in footprint(d/'cache')['files']
                    if Path(f['path']).name.startswith('runtime-')])
    save(args.output/'runtime-seeds.json',dict(harness_sha256=sha(__file__),seeds=seed_proofs))
    for ci,case in enumerate(selected):
        for engine in ee['engines']:
            if engine['kind']!='offscript' or 'learned' not in args.states:continue
            d=args.output/'setup'/engine['name']/case['case'];cache=d/'cache'
            seed_runtime(seeds[engine['name']],cache)
            pop=run_one(args,engine,case,cache,d/'population')
            pop.update(phase='population',state='learned',repetition=0);records.append(pop)
            prepared[engine['name'],case['case']]=(cache,list(dict.fromkeys(n['batch'] for n in pop['native_events'])))
        for state in args.states:
            for rep in range(args.reps):
                order=ee['engines'][(ci+rep)%len(ee['engines']):]+ee['engines'][:(ci+rep)%len(ee['engines'])]
                for engine in order:
                    d=args.output/'samples'/case['case']/state/engine['name']/str(rep+1)
                    expected=None;cache=d/'cache'
                    if engine['kind']=='offscript':
                        if state=='learned':
                            cache,ids=prepared[engine['name'],case['case']]
                            if engine['mode']=='lazy':expected=ids
                        elif state=='runtime_only':
                            seed_runtime(seeds[engine['name']],cache)
                    r=run_one(args,engine,case,cache,d/'sample',expected_native=expected,
                              expected_eager=state=='learned' and engine['kind']=='offscript' and engine['mode']=='eager',
                              cold_state=state if engine['kind']=='offscript' and state!='learned' else None,
                              cold_native_batches=next(r['native_hits'] for r in functional['records']
                                  if r['case']==case['case'] and r['engine']==engine['name']),
                              cold_seed_files=seed_proofs.get(engine['name'],{}).get('files'))
                    r.update(phase='trial',state=state,repetition=rep+1,
                             engine_cache_state=('known-classic-bytecode-artifact' if engine.get('mode')=='bytecode'
                                 else 'source-per-process') if engine['kind'].startswith('quickjs') else state)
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
    if args.probe_input:
        path=args.probe_input
        if path.read_text()!=program:raise RuntimeError('frozen flush program differs from common probe')
    else:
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
    save(args.output/'flush-proof.json',dict(results=results,script_sha256=sha(path),
         harness_sha256=sha(__file__),exec_stamp_sha256=args.exec_stamp_sha256))
    print(json.dumps(results,indent=2))


def verify(args):
    """Functional equivalence and native-proof setup; never a timed benchmark."""
    ee=engines(args.engines);source=json.loads(args.inputs.read_text())
    cases={c['case']:c for c in source['records']}
    if args.output.exists():raise RuntimeError('new verification directory required')
    if sha(args.exec_stamp)!=args.exec_stamp_sha256 or sha(args.rsswrap)!=RSSWRAP_SHA:raise RuntimeError('helper changed')
    scope(args);os.sched_setaffinity(0,{args.controller_cpu})
    args.output.mkdir(parents=True);proof=dict(schema='milestones functional proof v1',benchmark=False,
        interpretation='outputs/native coverage/flush only; build contention permitted; no performance conclusions',
        harness_sha256=sha(__file__),input_manifest_sha256=sha(args.inputs),resource_scope=resource_scope(args),
        engines=ee,records=[])
    warm=source['runtime_warm'];warmcase=dict(case='runtime-warm',path=warm['path'],sha256=warm['sha256'])
    seeds={}
    for engine in ee['engines']:
        if engine['kind']!='offscript':continue
        d=args.output/'setup'/engine['name']
        run_one(args,engine,warmcase,d/'cache',d/'warm',validate=False,perf=False)
        seeds[engine['name']]=d/'cache'
    if source.get('fixture_audit'):
        audit=source['fixture_audit'];reference=None;audits=[]
        for engine in ee['engines']:
            d=args.output/'fixture-audit'/engine['name'];cache=d/'cache'
            if engine['kind']=='offscript':seed_runtime(seeds[engine['name']],cache)
            r=run_one(args,engine,dict(case='fixture-audit',path=audit['path'],sha256=audit['sha256']),cache,d/'sample',validate=False,perf=False)
            lines=[x for x in Path(r['logs']['stdout']).read_text().splitlines() if x.startswith('FIXTURE_AUDIT ')]
            if len(lines)!=1:raise RuntimeError('missing fixture graph audit')
            graph=json.loads(lines[0][len('FIXTURE_AUDIT '):])
            if reference is not None and graph!=reference:
                save(args.output/'fixture-audit-mismatch.json',r);raise RuntimeError('fixture graph differs across engines')
            reference=graph;audits.append(dict(engine=engine['name'],sha256=hashlib.sha256(lines[0].encode()).hexdigest(),logs=r['logs']))
        proof['fixture_audit']=dict(source_sha256=audit['sha256'],engines=audits)
        save(args.output/'functional-proof.json',proof)
    for name in args.cases:
        case=cases[name];identity=None
        for engine in ee['engines']:
            d=args.output/name/engine['name'];cache=d/'cache'
            if engine['kind']=='offscript':
                seed_runtime(seeds[engine['name']],cache)
            r=run_one(args,engine,case,cache,d/'first',perf=False)
            if engine['kind']=='offscript':
                ids=list(dict.fromkeys(n['batch'] for n in r['native_events'])) if engine['mode']=='lazy' else None
                r=run_one(args,engine,case,cache,d/'learned',perf=False,expected_native=ids,
                          expected_eager=engine['mode']=='eager')
            observed=(r['result'],r['unmarked_stdout_sha256'],[(m['stage'],m['value']) for m in r['milestones']])
            if identity is not None and identity!=observed:
                raise RuntimeError('functional engine output mismatch for '+name)
            identity=observed
            proof['records'].append(dict(case=name,engine=engine['name'],result=r['result'],native_hits=r['native_hits'],
                compiler_attempts=r['compiler_attempts'],request_trace_count=len(r['native_requests']),
                eager_native_mapped=r['eager_native_mapped'],
                stages=[m['stage'] for m in r['milestones']],source_sha256=case['sha256'],logs=r['logs']))
            save(args.output/'functional-proof.json',proof)
            print('FUNCTIONAL',name,engine['name'],'ok','native',r['native_hits'],r['compiler_attempts'],flush=True)


def summarize(args):
    doc=json.loads(args.results.read_text());groups={}
    for r in doc['records']:
        if r['phase']=='trial':groups.setdefault((r['case'],r['state'],r['engine']['name']),[]).append(r)
    def summary(values):
        return dict(median=statistics.median(values),min=min(values),max=max(values))
    rows=[]
    for (case,state,engine),rr in sorted(groups.items()):
        row=dict(case=case,state=state,engine=engine,samples=len(rr),result=rr[0]['result'],
                 statistic='single exploratory observation, not a repeated median' if doc['plan'].get('exploratory') else 'repeated-sample median/range',
                 engine_cache_state=rr[0]['engine_cache_state'],
                 native_hits=[r['native_hits'] for r in rr],compiler_attempts=[r['compiler_attempts'] for r in rr],
                 contended_samples=sum(bool(r['active_builds_start']) for r in rr),milestones={})
        for key in ['instructions','cycles','user_s','system_s','peak_rss_mib','wall_s',
                    'common_launcher_before_exec_ms','exec_to_exit_receipt_ms']:
            row[key]=summary([r[key] for r in rr])
        for stage in [m['stage'] for m in rr[0]['milestones']]:
            events=[next(m for m in r['milestones'] if m['stage']==stage) for r in rr]
            row['milestones'][stage]={k:summary([m[k] for m in events]) for k in ['receipt_ms','exec_to_receipt_ms','internal_ms']}
            row['milestones'][stage]['receipt_interval_width_ms']=summary([m['receipt_interval_ms'][1]-m['receipt_interval_ms'][0] for m in events])
            if all('batch_ms' in m for m in events):row['milestones'][stage]['batch_ms']=summary([m['batch_ms'] for m in events])
        if all('cache_footprint' in r for r in rr):row['logical_cache_bytes']=summary([r['cache_footprint']['logical_bytes'] for r in rr])
        rows.append(row)
    result=dict(schema='lazy milestones summary v1',source=str(args.results.resolve()),source_sha256=sha(args.results),rows=rows,
                notes=['All clocks remain separate. Receipt is an upper bound; intervals and ranges are preserved.',
                       'Whole-process counters include common small launcher/helper work; no automatic subtraction.',
                       'Startup-only cases have no sustained-work milestone. Cache logical bytes are not physical I/O or live heap.'])
    if args.output:
        if args.output.exists():raise RuntimeError('preserve prior summary')
        save(args.output,result)
    print(json.dumps(result,indent=2))


def main():
    p=argparse.ArgumentParser(description=__doc__);sub=p.add_subparsers(dest='action',required=True)
    f=sub.add_parser('freeze');f.add_argument('--inputs',type=Path,default=DEFAULT_INPUTS);f.add_argument('--output',type=Path,required=True)
    f.add_argument('--host-normalization',action='store_true')
    f.add_argument('--fixture-shim',type=Path,default=AGENT_ROOT / 'bench/youtube/dom-shim.js')
    s=sub.add_parser('summarize');s.add_argument('--results',type=Path,required=True);s.add_argument('--output',type=Path)
    for name in ['run','probe','verify']:
        a=sub.add_parser(name);a.add_argument('--engines',type=Path,required=True);a.add_argument('--output',type=Path,required=True)
        a.add_argument('--rsswrap',type=Path,default=DEFAULT_RSSWRAP);a.add_argument('--cpu',type=int,default=9)
        a.add_argument('--exec-stamp',type=Path,required=True);a.add_argument('--exec-stamp-sha256',required=True)
        a.add_argument('--controller-cpu',type=int,default=0);a.add_argument('--memory',default='4G');a.add_argument('--timeout',type=int,default=900)
        a.add_argument('--allow-contended',action='store_true')
        if name=='probe':a.add_argument('--probe-input',type=Path,help='existing exact common flush source, for sealed bytecode artifacts')
        if name in {'run','verify'}:
            a.add_argument('--inputs',type=Path,required=True);a.add_argument('--cases',nargs='+',default=['network','base','acorn-jquery'])
        if name=='run':
            a.add_argument('--flush-proof',type=Path,required=True);a.add_argument('--functional-proof',type=Path,required=True)
            a.add_argument('--states',nargs='+',choices=['all_empty','runtime_only','learned'],default=['learned'])
            a.add_argument('--reps',type=int,default=3);a.add_argument('--execute',action='store_true')
            a.add_argument('--exploratory',action='store_true')
    args=p.parse_args()
    if args.action=='freeze':freeze(args)
    elif args.action=='summarize':summarize(args)
    elif args.action=='probe':probe(args)
    elif args.action=='verify':verify(args)
    else:measure(args)


if __name__=='__main__':main()
