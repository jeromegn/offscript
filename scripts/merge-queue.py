#!/usr/bin/env python3
"""Merge an agent branch into the campaign trunk only when it passes every gate.

In the trunk worktree, one merge at a time: merge the branch, reject protected
paths, build, then run the native-path integration tests and any integration tests the
branch changed, a Test262 selection, and the performance gate. The library tests and
js_regressions run only with --full-tests: the integrator's lane check runs them before a
branch is queued (user decision, 2026-11-06), and the full set runs before tier 0 ships. The Test262 selection is the stratified sample plus the branch's --path
selections, compiled in the shipping configuration. A variant that passes on
the trunk's recorded statuses must still pass. The performance gate measures
the merged CLI alternately with the trunk's CLI from before the merge. Any
failure undoes the merge. On success, the recorded statuses advance and the
golden target is refreshed for new agents.

  scripts/merge-queue.py merge agent/array-methods --path built-ins/Array/prototype
  scripts/merge-queue.py merge agent/date agent/object --paths-from date.files --paths-from object.files
  scripts/merge-queue.py statuses /data/ferro-agents/baselines/full   # adopt a full run
"""
import argparse
from datetime import datetime, timezone
import fcntl
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

SCRIPTS = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location('agents', SCRIPTS / 'agents.py')
agents = importlib.util.module_from_spec(spec)
spec.loader.exec_module(agents)
ROOT = agents.AGENT_ROOT
TRUNK = Path(os.environ.get('FERROSCRIPT_TRUNK_WORKTREE', ROOT / 'trunk'))
STATUSES = ROOT / 'trunk-status.json'
LOG = ROOT / 'merges.jsonl'
NATIVE_TESTS = ('pipeline', 'retained', 'buffers', 'modules', 'cli', 'benchmark')


# One merge runs at a time, so it gets one slot of each pool of its own and never
# waits behind agent builds and test runs.
POOLS = {'FERROSCRIPT_AGENT_SLOT_POOL': 'merge-', 'FERROSCRIPT_AGENT_BUILD_SLOTS': '1',
         'FERROSCRIPT_AGENT_UNIT_SLOTS': '1', 'FERROSCRIPT_AGENT_TEST_SLOTS': '1'}


def run(*command, env=None, check=True):
    print('+', ' '.join(map(str, command)), flush=True)
    return subprocess.run([str(c) for c in command], cwd=TRUNK, env={**os.environ, **POOLS, **(env or {})},
                          check=check)


def git(*args):
    return subprocess.run(['git', *args], cwd=TRUNK, check=True, text=True,
                          capture_output=True).stdout.strip()


def results(report):
    with (Path(report) / 'results.jsonl').open() as source:
        return {f'{row["path"]}|{row["mode"]}': row['status'] for row in map(json.loads, source)}


def test262(selection, output):
    """Run a Test262 selection in the shipping configuration; return its statuses."""
    env = {'FERROSCRIPT_AGENT_TEST_OPTIMIZED': '1',
           'FERROSCRIPT_AGENT_TEST_JOBS': os.environ.get('FERROSCRIPT_MERGE_TEST_JOBS', '8')}
    run(TRUNK / 'scripts/agent-test262.sh', *selection, '--output', output, env=env)
    return results(output)


# Timed scores swing tens of percent on this shared, busy host while the
# instruction counts barely move, so scores are reported, not gated.
SCORE_BUDGET = os.environ.get('FERROSCRIPT_MERGE_SCORE_BUDGET', '10')
SCORES = ['--score-budget', SCORE_BUDGET, '--identical-score-budget', SCORE_BUDGET,
          '--repetitions', os.environ.get('FERROSCRIPT_MERGE_SCORE_REPETITIONS', '1')]


class Rejected(Exception):
    pass


def release_build():
    """Build the shipping (release) CLI and return its path, or None on failure.
    The performance gate measures it: the test262 profile keeps every crate's
    debug assertions, which make Wasmtime's collector about 1.5 times slower."""
    command = ['systemd-run', '--user', '--scope', '--quiet', '--property=MemoryMax=16G',
               '--property=MemorySwapMax=0', 'taskset', '-c', os.environ.get('FERROSCRIPT_AGENT_CPUS', '0,1,4-17,20-31'),
               TRUNK / 'scripts/cargo.sh', 'build', '--locked', '--offline', '--release', '--bin', 'ferroscript']
    if run(*command, env={'CARGO_TARGET_DIR': str(TRUNK / 'target')}, check=False).returncode:
        return None
    return TRUNK / 'target/release/ferroscript'


def gates(head, paths, work, skip_perf, budgets, reference, allowed, accepted, full_tests=False, skip_test262=False):
    changed = git('diff', '--name-only', head, 'HEAD').splitlines()
    blocked = [name for name in changed if agents.protected(name) and name not in allowed]
    if blocked:
        raise Rejected(f'protected paths changed: {", ".join(blocked)}')
    if run(TRUNK / 'scripts/agent-cargo.sh', 'build', '--bin', 'ferroscript', check=False).returncode:
        raise Rejected('build failed')
    # The native TypeScript path shares the runtime but none of the Test262 or
    # js_regressions coverage, so its integration tests always run.
    # The library tests and js_regressions run in the integrator's lane check before
    # queueing; --full-tests repeats them here.
    tests = ['--lib', '--test', 'js_regressions'] if full_tests else []
    for name in NATIVE_TESTS:
        tests += ['--test', name]
    for name in changed:
        if (name.startswith('tests/') and name.count('/') == 1 and name.endswith('.rs') and (TRUNK / name).exists()
                and Path(name).stem not in NATIVE_TESTS):
            tests += ['--test', Path(name).stem]
    if run(TRUNK / 'scripts/agent-cargo.sh', 'test', *tests,
           env={'FERROSCRIPT_JS_VARIANTS': 'default,unoptimized',
                # Tests share one runtime per process; this bounds a regression.
                'FERROSCRIPT_AGENT_TEST_MEMORY_MAX': os.environ.get('FERROSCRIPT_MERGE_TEST_MEMORY_MAX', '8G')},
           check=False).returncode:
        raise Rejected('Rust or JavaScript regression tests failed')
    recorded = json.loads(STATUSES.read_text())['statuses']
    # User decision 2026-11-08: Test262 runs only when the user asks for it; benchmarks catch
    # bad breakage. --skip-test262 leaves conformance unchecked for this merge.
    statuses = {} if skip_test262 else test262(['--sample-per-group', '1'], work / 'sample')
    if paths and not skip_test262:
        statuses.update(test262([arg for path in paths for arg in ('--path', path)], work / 'paths'))
    regressed = sorted(key for key, status in statuses.items()
                       if recorded.get(key) == 'pass' and status != 'pass')
    fixed = sorted(key for key, status in statuses.items()
                   if recorded.get(key) != 'pass' and status == 'pass')
    if regressed:
        raise Rejected(f'{len(regressed)} Test262 variants regressed, e.g. {regressed[:5]}')
    perf = None
    if not skip_perf:
        ferro = release_build()
        if ferro is None:
            raise Rejected('release build failed')
        for attempt in range(2):  # Rerun once: shared-host noise is a few percent.
            perf = work / f'perf-{attempt}.json'
            if run(sys.executable, SCRIPTS / 'perf-gate.py', '--ferro', ferro, '--reference', reference,
                   '--output', perf, *SCORES, *budgets, check=False).returncode == 0:
                break
            failed = {row['metric'] for row in json.loads(perf.read_text())['comparison'] if row['failed']}
            if failed <= set(accepted):
                break
        else:
            failed = [row for row in json.loads(perf.read_text())['comparison'] if row['failed']]
            raise Rejected('performance gate failed: ' + ', '.join(
                f'{row["metric"]} {row["change"]:+.1%}' for row in failed))
    changes = {row['metric']: round(row['change'], 4)
               for row in json.loads(perf.read_text())['comparison']} if perf else {}
    return statuses, fixed, changes


def merge(args):
    with open(ROOT / 'merge.lock', 'w') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if git('status', '--porcelain', '--untracked-files=no'):
            sys.exit(f'trunk worktree {TRUNK} has uncommitted changes')
        trunk = git('rev-parse', '--abbrev-ref', 'HEAD')
        if trunk == 'HEAD':
            sys.exit(f'trunk worktree {TRUNK} is not on a branch')
        head = git('rev-parse', 'HEAD')
        started = time.time()
        budgets = [arg for name in ('size', 'compile') if getattr(args, f'{name}_budget') is not None
                   for arg in (f'--{name}-budget', str(getattr(args, f'{name}_budget')))]
        record = {'branches': args.branches, 'trunk_before': head, 'paths': args.path, 'perf_budgets': budgets,
                  'full_tests': args.full_tests,
                  'allowed_protected': args.allow_protected, 'accepted_regressions': args.accept_regression,
                  'started_utc': datetime.now(timezone.utc).isoformat()}
        with tempfile.TemporaryDirectory(prefix='merge-', dir=ROOT) as work:
            work = Path(work)
            # The trunk's own release CLI is the performance reference.
            reference = work / 'reference-ferroscript'
            if not args.skip_perf:
                built = release_build()
                if built is None:
                    sys.exit('the trunk does not build in the release profile')
                reference.write_bytes(built.read_bytes())
                reference.chmod(0o755)
            # Gate the candidate on a detached HEAD: the trunk branch moves only
            # after every gate passes, so branches rebased meanwhile never see it.
            # Several branches are merged in turn and gated once together.
            git('checkout', '--quiet', '--detach')
            try:
                conflicts = []
                for branch in args.branches:
                    if subprocess.run(['git', 'merge', '--no-ff', '--no-edit', '-m',
                                       f"Merge branch '{branch}' into {trunk}", branch], cwd=TRUNK).returncode:
                        subprocess.run(['git', 'merge', '--abort'], cwd=TRUNK)
                        conflicts.append(branch)
                record.update(conflicts=conflicts)
                if len(conflicts) == len(args.branches):
                    record.update(result='conflict')
                else:
                    try:
                        statuses, fixed, perf = gates(head, args.path, work, args.skip_perf, budgets, reference,
                                                      args.allow_protected, args.accept_regression, args.full_tests,
                                                      args.skip_test262)
                    except Rejected as reason:
                        record.update(result='rejected', reason=str(reason))
                    else:
                        candidate = git('rev-parse', 'HEAD')
                        git('checkout', '--quiet', trunk)
                        git('merge', '--ff-only', '--quiet', candidate)
            finally:
                if git('rev-parse', '--abbrev-ref', 'HEAD') != trunk:
                    git('checkout', '--quiet', '--force', trunk)
            if record.get('result') is None:
                data = json.loads(STATUSES.read_text())
                data['statuses'].update(statuses)
                data['commit'] = git('rev-parse', 'HEAD')
                STATUSES.write_text(json.dumps(data) + '\n')
                record.update(result='merged', trunk_after=data['commit'], newly_passing=len(fixed),
                              newly_passing_examples=fixed[:10], performance=perf)
                subprocess.run([sys.executable, SCRIPTS / 'agents.py', 'golden', '--commit', data['commit']])
        record['seconds'] = round(time.time() - started)
        with LOG.open('a') as log:
            log.write(json.dumps(record) + '\n')
        print(json.dumps(record, indent=2))
        sys.exit(0 if record['result'] == 'merged' else 1)


def statuses(args):
    """Adopt a complete run's statuses as the trunk's recorded statuses."""
    report = json.loads((args.report / 'report.json').read_text())
    if not report.get('complete') or report['settings'].get('unoptimized'):
        sys.exit('adopt only a complete shipping-configuration report')
    STATUSES.write_text(json.dumps({'commit': args.commit or git('rev-parse', 'HEAD'),
                                    'report': str(args.report), 'statuses': results(args.report)}) + '\n')
    print(f'recorded {STATUSES}')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    new = commands.add_parser('merge', help='merge a branch if it passes the gates')
    new.add_argument('branches', nargs='+', metavar='BRANCH')
    new.add_argument('--path', action='append', default=[], help='Test262 path or directory the branch targets')
    new.add_argument('--paths-from', type=Path, action='append', default=[],
                     help='file with one Test262 path per line, added to --path')
    new.add_argument('--skip-perf', action='store_true', help='skip the performance gate (integrator use)')
    new.add_argument('--skip-test262', action='store_true', help='skip Test262 (user decision 2026-11-08: run it only on request)')
    new.add_argument('--full-tests', action='store_true',
                     help='also run the library tests and js_regressions (the lane check normally runs them)')
    new.add_argument('--size-budget', type=float, help='approve larger output growth for this merge, e.g. 0.05')
    new.add_argument('--compile-budget', type=float, help='approve slower compilation for this merge')
    new.add_argument('--accept-regression', action='append', default=[], metavar='METRIC',
                     help='approve a measured regression of this perf-gate metric, e.g. splay.score')
    new.add_argument('--allow-protected', action='append', default=[], metavar='PATH',
                     help='approve a change to this protected path after review')
    new.set_defaults(run=merge)
    adopt = commands.add_parser('statuses', help=statuses.__doc__)
    adopt.add_argument('report', type=Path)
    adopt.add_argument('--commit', help='commit the report measured (default: trunk HEAD)')
    adopt.set_defaults(run=statuses)
    args = parser.parse_args()
    for source in getattr(args, 'paths_from', []):
        args.path += [line.strip() for line in source.read_text().splitlines() if line.strip()]
    if getattr(args, 'path', None):
        args.path = list(dict.fromkeys(args.path))
    args.run(args)


if __name__ == '__main__':
    main()
