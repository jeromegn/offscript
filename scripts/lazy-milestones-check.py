#!/usr/bin/env python3
"""Functional failure-path checks for the milestone controller, not benchmarks."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import sys
import time
from types import SimpleNamespace

sys.dont_write_bytecode=True

p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--exec-stamp',type=Path,required=True)
p.add_argument('--exec-stamp-sha256',required=True)
p.add_argument('--output',type=Path,required=True)
args=p.parse_args()
spec=importlib.util.spec_from_file_location('milestone_fault_controller',Path(__file__).with_name('lazy-milestones.py'))
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
if args.output.exists():raise RuntimeError('preserve prior checks; use a new output directory')
args.output.mkdir(parents=True)
fake=args.output/'fake-engine.py'
fake.write_text('''#!/usr/bin/env python3
import json,os,sys,time
scenario=open(sys.argv[-1]).read().strip()
if scenario=='closed-pipes':
    os.close(1);os.close(2);time.sleep(60)
if scenario=='continuous-output':
    while True: os.write(1,b'x'*1024+b'\\n')
if scenario in {'leader-exited','escaped-pipe'}:
    pid=os.fork()
    if pid: os._exit(0)
    if scenario=='escaped-pipe':os.setsid()
    open(sys.argv[-1]+'.pid','w').write(str(os.getpid()))
    time.sleep(60);os._exit(0)
if scenario in {'malformed','read-error'}:
    print('MILESTONE {bad',flush=True);time.sleep(60)
for stage in ['first_js','library_ready','first_result','program_done']:
    print('MILESTONE '+json.dumps({'stage':stage,'internal_ms':0,'value':'ok'}),flush=True)
print('RESULT '+json.dumps({'workload':'fake','iterations':0,'digest':'ok'}),flush=True)
print('lazy unit: mapped from the cache',file=sys.stderr,flush=True)
if scenario=='event-no-request':
    print('ferroscript-lazy: batch 0 (1 functions, 4 bytes) for function 0: native cache hit, compiler attempts 0',file=sys.stderr,flush=True)
if scenario=='request-no-event':
    print('ferroscript-lazy-state: store 0 program abc batch 0 data 0 table 0 native Babc',file=sys.stderr,flush=True)
''')
fake.chmod(0o755)
engine=dict(name='fake-functional-child',kind='ferro',mode='lazy',binary=str(fake.resolve()),sha256=m.sha(fake),source_commit='functional-fault-fixture',build={})
runargs=SimpleNamespace(cpu=1,timeout=0.25,allow_contended=True,rsswrap=m.DEFAULT_RSSWRAP,
                        exec_stamp=args.exec_stamp,exec_stamp_sha256=args.exec_stamp_sha256)
if m.sha(args.exec_stamp)!=args.exec_stamp_sha256 or m.sha(runargs.rsswrap)!=m.RSSWRAP_SHA:raise RuntimeError('helper mismatch')
checks=[]
for scenario in ['malformed','closed-pipes','continuous-output','leader-exited','escaped-pipe',
                 'read-error','missing-native','event-no-request','request-no-event','zero-allowed']:
    d=args.output/scenario;d.mkdir();source=d/'scenario.txt';source.write_text(scenario)
    case=dict(case=scenario,path=str(source.resolve()),sha256=m.sha(source),stages=m.STAGES,iterations=0,
              native_request_expectation='zero' if scenario=='zero-allowed' else 'positive')
    original=m.os.read;injected=[False]
    def read(fd,length):
        if scenario=='read-error' and length==65536 and not injected[0]:
            injected[0]=True
            raise OSError('injected stream read failure')
        return original(fd,length)
    m.os.read=read
    began=time.monotonic();error=None
    try:
        m.run_one(runargs,engine,case,d/'cache',d/'sample',expected_native=[],perf=False)
    except RuntimeError as caught:
        error=str(caught)
    finally:
        m.os.read=original
    elapsed=time.monotonic()-began
    record=json.loads((d/'sample.json').read_text())
    # An intentionally setsid-escaped fake is outside the original process
    # group; this test owns its exact PID and removes it after checking the
    # controller's hard drain bound. Frozen classic workloads spawn no children.
    if scenario=='escaped-pipe':
        owned=int(source.with_name(source.name+'.pid').read_text())
        try:os.kill(owned,9)
        except ProcessLookupError:pass
    if scenario=='zero-allowed':
        if error:raise RuntimeError('explicit zero control rejected: '+error)
    elif not error:raise RuntimeError('fault accepted: '+scenario)
    if elapsed>6:raise RuntimeError('cleanup wait unbounded: '+scenario)
    if not (d/'sample.stdout').exists() or not (d/'sample.stderr').exists():raise RuntimeError('raw evidence missing')
    if scenario in {'malformed','closed-pipes','continuous-output','leader-exited','escaped-pipe'} and not record['timed_out']:raise RuntimeError('timeout not recorded')
    if scenario=='read-error' and not record['stream_error']:raise RuntimeError('read failure not recorded')
    # start_new_session confines every child to this group. A killed group may
    # briefly contain an adopted zombie, so record rather than infer live work
    # from killpg(0) alone; the launched chain is synchronously reaped.
    if record['rc']==-999:raise RuntimeError('launched process chain not reaped')
    checks.append(dict(scenario=scenario,passed=True,error=error,cleanup_elapsed_s=elapsed,
                       rc=record['rc'],timed_out=record['timed_out'],stream_error=record['stream_error']))
m.save(args.output/'checks.json',dict(benchmark=False,controller_sha256=m.sha(Path(m.__file__)),checks=checks))
print(json.dumps(checks,indent=2))
