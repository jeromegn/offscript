#!/usr/bin/env python3
"""Record measured checkpoints and render comparable Test262 series from Git history."""
import argparse
from collections import defaultdict
from datetime import datetime, timezone
import hashlib
import html
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent.parent
LEDGER = ROOT / 'tests/test262-progress.json'


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def record(directory, label, reference, source_revision=None):
    directory = directory.resolve()
    report_path = directory / 'report.json'
    report = json.loads(report_path.read_text())
    if not report['complete'] or list(report['engines']) != ['ferro']:
        raise ValueError('only complete Ferro-only reports can become measurements')
    # Immutable snapshots remain verifiable after the source tree evolves.
    for name in ['runner.py', 'selection.json', 'pin.json']:
        path = directory / name
        if sha(path) != report['hashes'][str(path)]:
            raise ValueError(f'changed report input: {path}')
    rows = [json.loads(line) for line in (directory / 'results.jsonl').read_text().splitlines()]
    expected = {(e['path'], mode) for e in json.loads((directory / 'selection.json').read_text()) for mode in e['variants']}
    if len(rows) != len(expected) or {(r['path'], r['mode']) for r in rows} != expected:
        raise ValueError('missing or duplicated result variants')
    engine = report['engines']['ferro']
    counts = dict(__import__('collections').Counter(r['status'] for r in rows))
    if counts != engine['statuses']:
        raise ValueError('report counts disagree with raw results')
    binary = str(Path(report['settings']['ferro']).resolve())
    series = {'pin':report['pin']['revision'], 'selection':sha(directory/'selection.json'),
              'adapter':report['adapter_sha256'], 'protocol':report['settings'].get('adapter','legacy'),
              'timeout':report['settings']['timeout']}
    if source_revision:
        source_revision = subprocess.check_output(['git','rev-parse','--verify',source_revision+'^{commit}'],cwd=ROOT,text=True).strip()
    measurement = {'id':sha(report_path), 'label':label, 'reference_only':reference,
        'source_revision': source_revision or ('pre-git' if reference else 'introducing-commit'),
        'recorded_utc':datetime.now(timezone.utc).isoformat(), 'series':series,
        'report':str(directory.relative_to(ROOT)) if directory.is_relative_to(ROOT) else str(directory),
        'binary_sha256':report['hashes'][binary], 'files':engine['files'], 'variants':engine['variants'],
        'statuses':counts, 'positive':engine['breakdown']['phase'].get('positive',{}),
        'files_all_variants_pass':engine['files_all_selected_variants_pass']}
    ledger = json.loads(LEDGER.read_text()) if LEDGER.exists() else {'schema':1,'measurements':[]}
    if any(m['id'] == measurement['id'] for m in ledger['measurements']):
        raise ValueError('report already recorded')
    ledger['measurements'].append(measurement)
    LEDGER.write_text(json.dumps(ledger,indent=2)+'\n')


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
    return result


def chart(output):
    ledger = json.loads(LEDGER.read_text())
    groups = defaultdict(list)
    commits = revisions()
    for row in ledger['measurements']:
        groups[json.dumps(row['series'],sort_keys=True)].append(row)
    height = 90 + 260 * len(groups)
    svg = [f'<svg xmlns="http://www.w3.org/2000/svg" width="1100" height="{height}" viewBox="0 0 1100 {height}">',
        '<rect width="100%" height="100%" fill="#101827"/>',
        '<g font-family="sans-serif" fill="#e5e7eb">',
        '<text x="35" y="32" font-size="22">Ferroscript Test262 progress</text>',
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
        for r in ledger['measurements']],indent=2)+'\n')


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
