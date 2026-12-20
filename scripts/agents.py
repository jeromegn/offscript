#!/usr/bin/env python3
"""Worktrees for parallel agents, each with a reflinked clone of a warm target.

The golden worktree is built at one commit with scripts/agent-cargo.sh. A new
agent worktree receives a copy-on-write clone of that target, so it starts warm
without copying data or rebuilding dependencies. Requires a reflink-capable
filesystem (XFS or Btrfs); the clone fails rather than copying tens of GB.
See docs/agent-workflow.md.
"""
import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import fcntl
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

SCRIPTS = Path(__file__).resolve().parent
DEFAULT_BASE = 'main'
AGENT_ROOT = Path(os.environ.get('OFFSCRIPT_AGENT_ROOT', '/data/ferro-agents'))
GOLDEN = AGENT_ROOT / 'golden'
METADATA = AGENT_ROOT / 'golden.json'
# Paths no agent branch may change. The integrator records and renders the
# ledgers; the merge queue runs the measurement and gate code from the merged
# tree, so a branch must not be able to change how it is judged.
PROTECTED = ['tests/test262-progress.json', 'tests/test262-campaign.json',
             'docs/test262-progress.json', 'docs/test262-progress.svg',
             'tests/test262-pin.json', 'src/conformance.rs',
             'scripts/test262.py', 'scripts/test262_groups.py', 'scripts/test262-bootstrap.js',
             'scripts/test262-progress.py', 'scripts/test262-clusters.py', 'scripts/perf-gate.py',
             'scripts/bench-zoo-generalization.py', 'scripts/merge-queue.py', 'scripts/agents.py',
             'scripts/agent-cargo.sh', 'scripts/agent-test262.sh', 'scripts/cargo.sh',
             'vendor/javascript-zoo/']


def protected(name):
    return any(name == path or (path.endswith('/') and name.startswith(path)) for path in PROTECTED)
# Source files of an unmodified clone predate every golden build output.
CLONE_MTIME = 946684800  # 2000-01-01T00:00:00Z


def git(*args, cwd=None, capture=True):
    result = subprocess.run(['git', *args], cwd=cwd, check=True, text=True,
                            capture_output=capture)
    # The leading space in " M path" is the index column of git status --porcelain.
    return result.stdout.rstrip('\n') if capture else None


def repository():
    """The main checkout, which owns the shared Test262 archive in target/tools."""
    return Path(git('rev-parse', '--path-format=absolute', '--git-common-dir', cwd=SCRIPTS)).parent


@contextmanager
def golden_lock(exclusive):
    AGENT_ROOT.mkdir(parents=True, exist_ok=True)
    with open(AGENT_ROOT / 'golden.lock', 'w') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX if exclusive else fcntl.LOCK_SH)
        yield


def reflink(source, destination):
    subprocess.run(['cp', '-a', '--reflink=always', str(source), str(destination)], check=True)


def golden(args):
    """Build or refresh the golden target at a commit."""
    commit = git('rev-parse', '--verify', args.commit + '^{commit}', cwd=SCRIPTS)
    source = GOLDEN / 'src'
    target = source / 'target'
    with golden_lock(exclusive=True):
        if not source.exists():
            GOLDEN.mkdir(parents=True, exist_ok=True)
            git('worktree', 'add', '--detach', str(source), commit, cwd=SCRIPTS, capture=False)
        else:
            # Only files that differ get new mtimes, so Cargo rebuilds just those crates.
            git('checkout', '--detach', commit, cwd=source, capture=False)
        if args.seed and not (target / 'test262').exists():
            target.mkdir(exist_ok=True)
            reflink(Path(args.seed) / 'test262', target / 'test262')
        target.mkdir(exist_ok=True)
        tools = target / 'tools'
        if not tools.exists():
            tools.symlink_to(repository() / 'target/tools')
        METADATA.unlink(missing_ok=True)
        builds = [['build', '--bin', 'offscript']]
        if (source / 'tests/js_regressions.rs').exists():
            builds.append(['test', '--test', 'js_regressions', '--no-run'])
        # A first or dependency-changing build recompiles Cranelift and Wasmtime.
        env = {'OFFSCRIPT_AGENT_BUILD_MEMORY_MAX': '8G', **os.environ}
        for build in builds:
            subprocess.run([str(SCRIPTS / 'agent-cargo.sh'), *build], cwd=source, env=env, check=True)
        METADATA.write_text(json.dumps({
            'commit': commit, 'built_utc': datetime.now(timezone.utc).isoformat(),
            'builds': builds}, indent=2) + '\n')
    print(f'golden target for {commit[:12]} at {target}')


def create(args):
    """Create an agent worktree on a new branch with a clone of the golden target."""
    path = AGENT_ROOT / 'agents' / args.name
    branch = args.branch or f'agent/{args.name}'
    with golden_lock(exclusive=False):
        if not METADATA.exists():
            sys.exit('no golden target; run scripts/agents.py golden first')
        built = json.loads(METADATA.read_text())['commit']
        base = git('rev-parse', '--verify', (args.base or built) + '^{commit}', cwd=SCRIPTS)
        path.parent.mkdir(parents=True, exist_ok=True)
        git('worktree', 'add', '-b', branch, str(path), base, cwd=SCRIPTS, capture=False)
        reflink(GOLDEN / 'src/target', path / 'target')
    if base == built:
        # Identical sources: make Cargo trust the cloned outputs instead of
        # recompiling every local crate because checkout gave files new mtimes.
        for name in git('ls-files', '-z', cwd=path).split('\0'):
            file = path / name
            if name and file.is_file() and not file.is_symlink():
                os.utime(file, (CLONE_MTIME, CLONE_MTIME))
    else:
        print(f'note: base {base[:12]} differs from the golden commit {built[:12]}; '
              'the first build recompiles the changed crates', file=sys.stderr)
    print(f'{path}\nbranch {branch} at {base[:12]}')


def remove(args):
    path = AGENT_ROOT / 'agents' / args.name
    git('worktree', 'remove', '--force', str(path), cwd=SCRIPTS, capture=False)
    if args.delete_branch:
        git('branch', '-D', args.branch or f'agent/{args.name}', cwd=SCRIPTS, capture=False)


def changed_paths(path, base):
    merge_base = git('merge-base', base, 'HEAD', cwd=path)
    committed = git('diff', '--name-only', merge_base, 'HEAD', cwd=path).splitlines()
    uncommitted = git('status', '--porcelain', '--untracked-files=all', cwd=path).splitlines()
    return sorted(set(committed) | {line[3:].split(' -> ')[-1] for line in uncommitted})


def check(args):
    """Reject protected paths in a branch; warn about new per-feature test binaries."""
    path = Path(args.path).resolve() if args.path else AGENT_ROOT / 'agents' / args.name
    changed = changed_paths(path, args.base)
    blocked = [name for name in changed if protected(name)]
    existing = set(git('ls-tree', '--name-only', args.base, 'tests/', cwd=path).splitlines())
    for name in changed:
        if (name.startswith('tests/') and name.count('/') == 1 and name.endswith('.rs')
                and name not in existing and (path / name).exists()):
            print(f'warning: {name} adds an integration test binary; prefer tests/js/', file=sys.stderr)
    for name in blocked:
        print(f'error: {name} is maintained by the integrator', file=sys.stderr)
    sys.exit(1 if blocked else 0)


def listing(_args):
    for line in git('worktree', 'list', '--porcelain', cwd=SCRIPTS).split('\n\n'):
        fields = dict(part.split(' ', 1) for part in line.splitlines() if ' ' in part)
        worktree = Path(fields.get('worktree', ''))
        if worktree.parent == AGENT_ROOT / 'agents':
            branch = fields.get('branch', 'detached').removeprefix('refs/heads/')
            ahead = git('rev-list', '--count', f'{DEFAULT_BASE}..HEAD', cwd=worktree)
            print(f'{worktree.name:24} {branch:32} {fields["HEAD"][:12]} +{ahead}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    build = commands.add_parser('golden', help=golden.__doc__)
    build.add_argument('--commit', default=DEFAULT_BASE)
    build.add_argument('--seed', help='reflink an existing target directory before the first build')
    build.set_defaults(run=golden)
    new = commands.add_parser('create', help=create.__doc__)
    new.add_argument('name')
    new.add_argument('--base', help='commit to branch from (default: the golden commit)')
    new.add_argument('--branch', help='branch name (default: agent/NAME)')
    new.set_defaults(run=create)
    drop = commands.add_parser('remove')
    drop.add_argument('name')
    drop.add_argument('--branch')
    drop.add_argument('--delete-branch', action='store_true')
    drop.set_defaults(run=remove)
    verify = commands.add_parser('check', help=check.__doc__)
    verify.add_argument('name', nargs='?')
    verify.add_argument('--path', help='worktree to check instead of an agent name')
    verify.add_argument('--base', default=DEFAULT_BASE,
                        help='comparison branch or commit (default: %(default)s)')
    verify.set_defaults(run=check)
    show = commands.add_parser('list', help=f'List agent worktrees and commits ahead of {DEFAULT_BASE}.')
    show.set_defaults(run=listing)
    args = parser.parse_args()
    if args.command == 'check' and not (args.name or args.path):
        parser.error('check needs an agent name or --path')
    args.run(args)


if __name__ == '__main__':
    main()
