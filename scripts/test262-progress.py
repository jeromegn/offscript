#!/usr/bin/env python3
"""Record measured checkpoints and render comparable Test262 series from Git history."""
import argparse
from collections import defaultdict
from datetime import datetime, timezone
import hashlib
import html
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent
# Frozen: measurements recorded before parallel branches. Each newer measurement
# is its own file, so concurrent branches never edit the same ledger file.
LEDGER = ROOT / 'tests/test262-progress.json'
MEASUREMENTS = ROOT / 'tests/test262-progress'


def sha(path):
    hasher = hashlib.sha256()
    with path.open('rb') as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b''):
            hasher.update(chunk)
    return hasher.hexdigest()


def snapshot_binary_hash(hashes, setting):
    """Find the recorded executable even if its original path is now a symlink."""
    path = Path(setting)
    for candidate in (str(path.resolve()), os.path.abspath(path)):
        if candidate in hashes:
            return hashes[candidate]
    raise ValueError('recorded executable path missing from report')


def recorded_snapshot_hash(report, directory, name):
    """Find a report's own snapshot digest after the report is relocated."""
    hashes = report['hashes']
    current = str(directory / name)
    if current in hashes:
        return hashes[current]
    output = report.get('settings', {}).get('output')
    if output is not None:
        parts = Path(output).parts
        matches = [digest for path, digest in hashes.items()
                   if Path(path).name == name and
                   (not parts or Path(path).parent.parts[-len(parts):] == parts)]
    else:
        matches = [digest for path, digest in hashes.items() if Path(path).name == name]
    if not matches or len(set(matches)) != 1:
        raise ValueError(f'missing or ambiguous recorded {name} snapshot')
    return matches[0]


def verify_adapter_bootstrap(report, directory):
    """Verify the exact bootstrap used by new adapter reports; keep legacy reports readable."""
    expected = report.get('adapter_bootstrap_sha256')
    if expected is None:
        return
    path = directory / 'test262-bootstrap.js'
    if not path.is_file():
        raise ValueError(f'missing report input snapshot: {path}')
    recorded = recorded_snapshot_hash(report, directory, path.name)
    actual = sha(path)
    if recorded != expected or actual != expected:
        raise ValueError(f'changed report input: {path}')


def record(directory, label, reference, source_revision=None):
    directory = directory.resolve()
    report_path = directory / 'report.json'
    report = json.loads(report_path.read_text())
    if not report['complete'] or list(report['engines']) != ['offscript']:
        raise ValueError('only complete Offscript-only reports can become measurements')
    if report['settings'].get('unoptimized'):
        raise ValueError('unoptimized compiler runs are not shipping-configuration measurements')
    # Immutable snapshots remain verifiable after the source tree evolves.
    for name in ['runner.py', 'selection.json', 'pin.json']:
        path = directory / name
        if sha(path) != recorded_snapshot_hash(report, directory, name):
            raise ValueError(f'changed report input: {path}')
    verify_adapter_bootstrap(report, directory)
    result_path = directory / 'results.jsonl'
    result_digest = report.get('results_sha256')
    if result_digest is not None and sha(result_path) != result_digest:
        raise ValueError('changed report results')
    expected = {(e['path'], mode): e['sha256']
                for e in json.loads((directory / 'selection.json').read_text()) for mode in e['variants']}
    seen = set()
    counts = __import__('collections').Counter()
    origins = __import__('collections').Counter()
    with result_path.open() as source:
        for line in source:
            row = json.loads(line)
            key = row['path'], row['mode']
            if key not in expected or key in seen or row.get('engine') != 'offscript' or row.get('source_sha256') != expected[key]:
                raise ValueError('unexpected, duplicated or changed result variant')
            seen.add(key)
            counts[row['status']] += 1
            if 'reused_from' in row:
                integrity = row.get('reused_integrity', 'legacy-unhashed')
                if integrity not in {'sha256', 'legacy-unhashed'}:
                    raise ValueError('invalid reused result integrity')
                origins[integrity] += 1
    if len(seen) != len(expected):
        raise ValueError('missing result variants')
    if 'reused_integrity' in report and dict(origins) != report['reused_integrity']:
        raise ValueError('report reuse integrity disagrees with result rows')
    engine = report['engines']['offscript']
    counts = dict(counts)
    if counts != engine['statuses']:
        raise ValueError('report counts disagree with raw results')
    binary_hash = snapshot_binary_hash(report['hashes'], report['settings']['offscript'])
    series = {'pin':report['pin']['revision'], 'selection':sha(directory/'selection.json'),
              'adapter':report['adapter_sha256'], 'protocol':report['settings'].get('adapter','legacy'),
              'timeout':report['settings']['timeout']}
    if 'harness_hashes' in report:
        series['harness'] = hashlib.sha256(json.dumps(report['harness_hashes'],sort_keys=True,
            separators=(',',':')).encode()).hexdigest()
    if source_revision:
        source_revision = subprocess.check_output(['git','rev-parse','--verify',source_revision+'^{commit}'],cwd=ROOT,text=True).strip()
    measurement = {'id':sha(report_path), 'label':label, 'reference_only':reference,
        'source_revision': source_revision or ('pre-git' if reference else 'introducing-commit'),
        'recorded_utc':datetime.now(timezone.utc).isoformat(), 'series':series,
        'report':str(directory.relative_to(ROOT)) if directory.is_relative_to(ROOT) else str(directory),
        'binary_sha256':binary_hash,
        'result_integrity':'sha256' if result_digest is not None and not origins['legacy-unhashed'] else 'legacy-unhashed',
        'files':engine['files'], 'variants':engine['variants'],
        'statuses':counts, 'positive':engine['breakdown']['phase'].get('positive',{}),
        'files_all_variants_pass':engine['files_all_selected_variants_pass']}
    if any(m['id'] == measurement['id'] for m in measurements()):
        raise ValueError('report already recorded')
    MEASUREMENTS.mkdir(parents=True,exist_ok=True)
    (MEASUREMENTS/f'{measurement["id"]}.json').write_text(json.dumps(measurement,indent=2)+'\n')


def measurements():
    """Frozen ledger entries, then per-file measurements in recording order."""
    frozen = json.loads(LEDGER.read_text())['measurements'] if LEDGER.exists() else []
    recorded = [json.loads(path.read_text()) for path in MEASUREMENTS.glob('*.json')]
    return frozen + sorted(recorded,key=lambda m:(m['recorded_utc'],m['id']))


def revisions():
    """Associate each immutable measurement with its introducing commit."""
    result = {}
    command = subprocess.run(['git','log','--reverse','--format=%H','--',str(LEDGER.relative_to(ROOT))],
        cwd=ROOT,text=True,capture_output=True)
    for commit in command.stdout.splitlines():
        snapshot = subprocess.run(['git','show',f'{commit}:{LEDGER.relative_to(ROOT)}'],cwd=ROOT,
            capture_output=True,text=True,check=True)
        for measurement in json.loads(snapshot.stdout)['measurements']:
            result.setdefault(measurement['id'],commit)
    # A measurement file is introduced by the commit that added it.
    added = subprocess.run(['git','log','--reverse','--diff-filter=A','--format=commit %H','--name-only',
        '--',str(MEASUREMENTS.relative_to(ROOT))],cwd=ROOT,text=True,capture_output=True)
    commit = None
    for line in added.stdout.splitlines():
        if line.startswith('commit '):
            commit = line.removeprefix('commit ')
        elif line:
            result.setdefault(Path(line).stem,commit)
    return result


def chart(output):
    ledger = measurements()
    groups = defaultdict(list)
    commits = revisions()
    for row in ledger:
        groups[json.dumps(row['series'],sort_keys=True)].append(row)
    height = 90 + 260 * len(groups)
    svg = [f'<svg xmlns="http://www.w3.org/2000/svg" width="1100" height="{height}" viewBox="0 0 1100 {height}">',
        '<rect width="100%" height="100%" fill="#101827"/>',
        '<g font-family="sans-serif" fill="#e5e7eb">',
        '<text x="35" y="32" font-size="22">Offscript Test262 progress</text>',
        '<text x="35" y="57" font-size="13">Separate panels have different selections or adapters. Counts are not ES specification coverage.</text>']
    for panel, rows in enumerate(groups.values()):
        top = 90 + panel * 260
        total = rows[0]['variants']
        svg.append(f'<text x="35" y="{top+15}" font-size="16">{total:,} variants · {html.escape(rows[0]["series"]["protocol"])} · timeout {rows[0]["series"]["timeout"]}s</text>')
        svg.append(f'<path d="M 90 {top+40} V {top+185} H 1040" fill="none" stroke="#64748b"/>')
        for n in (0,total):
            y=top+185-145*n/total
            svg.append(f'<text x="80" y="{y+4}" font-size="12" text-anchor="end">{n:,}</text>')
        points=[]
        for i,row in enumerate(rows):
            x=120+880*i/max(1,len(rows)-1); passed=row['statuses'].get('pass',0);y=top+185-145*passed/total
            points.append(f'{x},{y}')
            label=html.escape(row['label']); revision=commits.get(row['id'],'working tree')[:10]
            title=html.escape(f'{row["label"]}: {passed}/{total}; introducing commit {revision}; '+('pre-git reference' if row['reference_only'] else 'measured checkpoint'))
            svg.append(f'<circle cx="{x}" cy="{y}" r="5" fill="#34d399"><title>{title}</title></circle>')
            svg.append(f'<text x="{x}" y="{y-12}" font-size="13" text-anchor="middle">{passed:,}</text>')
            svg.append(f'<text x="{x}" y="{top+210}" font-size="12" text-anchor="middle">{label}</text>')
            # Labels, not self-referential commit hashes, keep the checked-in
            # chart reproducible; commit associations are emitted in JSON below.
            if row['reference_only']:
                svg.append(f'<text x="{x}" y="{top+229}" font-size="11" text-anchor="middle">pre-git reference</text>')
        svg.append(f'<polyline points="{" ".join(points)}" fill="none" stroke="#34d399" stroke-width="2"/>')
    svg.extend(['</g>','</svg>'])
    output.parent.mkdir(parents=True,exist_ok=True)
    output.write_text('\n'.join(svg)+'\n')
    output.with_suffix('.json').write_text(json.dumps([
        {**r,'introducing_commit':commits.get(r['id']),
         'source_commit':commits.get(r['id']) if r.get('source_revision','introducing-commit') == 'introducing-commit'
             and not r['reference_only'] else r.get('source_revision')}
        for r in ledger],indent=2)+'\n')


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    commands=parser.add_subparsers(dest='command',required=True)
    add=commands.add_parser('record');add.add_argument('--report',type=Path,required=True)
    add.add_argument('--label',required=True);add.add_argument('--reference',action='store_true')
    add.add_argument('--source-revision',help='tested source commit when recording a frozen older binary')
    draw=commands.add_parser('chart');draw.add_argument('--output',type=Path,default=ROOT/'target/test262-progress.svg')
    args=parser.parse_args()
    if args.command=='record': record(args.report,args.label,args.reference,args.source_revision)
    else: chart(args.output)


if __name__=='__main__': main()
