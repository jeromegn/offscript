#!/usr/bin/env python3
"""Group failing Test262 variants by a normalized failure signature.

Reads a structured runner report directory and writes clusters.json, listing
every member variant, and a ranked clusters.md. A signature combines the status
with the error type and message, compiler diagnostic, panic message, trapping
Wasm function or harness blocker, with source positions and test-specific values
removed. Thrown messages require a binary that records them (outcome.message).
A cluster suggests a shared cause; it does not prove one.

  python3 scripts/test262-clusters.py /data/ferro-agents/baselines/full [--top 150]
"""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import re

ASYNC_FAIL = 'Test262:AsyncTestFailure:'
# Test262 assertion messages end with a fixed template after the test's own
# description; the template identifies the kind of check that failed.
ASSERTION = re.compile(r'(Expected SameValue\(«.*?», «.*?»\) to be (?:true|false)|'
                       r'Expected a \w+ (?:but got a \w+|to be thrown but no exception was thrown at all)|'
                       r'Actual \[.*?\] and expected \[.*?\] should have the same contents\.?)')


def outcome(row):
    """The outcome the runner classified: shared batch, individual process or preflight."""
    if row.get('outcome'):
        return row['outcome']
    for process in reversed(row.get('processes') or []):
        try:
            value = json.loads(process.get('stdout') or '')
        except ValueError:
            continue
        if isinstance(value, dict) and value.get('protocol') == 1:
            return value
    return row.get('preflight_outcome') or {}


def normalize(text, limit=160):
    text = re.sub(r' at line \d+, col \d+', '', text)
    # testWithTypedArrayConstructors names the constructor under test.
    text = re.sub(r' ?\(Testing with \w+(?: and [^)]*)?\.?\)', '', text)
    text = re.sub(r'«[^»]*»', '«»', text)
    text = re.sub(r'\[[^\]]*\]', '[]', text)
    text = re.sub(r'0x[0-9a-fA-F]+|\b\d+(?:\.\d+)?\b', 'N', text)
    text = re.sub(r'\s+', ' ', text).strip()
    return text[:limit]


def panic(row):
    for process in reversed(row.get('processes') or []):
        match = re.search(r"panicked at (?:.*/)?([^/:\n]+):\d+:\d+:\n([^\n]*)", process.get('stderr') or '')
        if match:
            return f'{match[1]}: {match[2]}'
    return None


def trap_frame(diagnostic):
    for frame in re.findall(r'<unknown>!(\S+)', diagnostic or ''):
        if not re.match(r'fs_test_case_\d+$|init$|outer_init$', frame):
            return frame
    return 'unknown frame'


def signature(row):
    status = row['status']
    value = outcome(row)
    if status == 'harness-blocked':
        return f'{status}: {row.get("reason", "")}'
    if status == 'compiler-crash':
        return f'{status}: {normalize(panic(row) or value.get("diagnostic") or "no panic message")}'
    if status == 'runtime-crash':
        return f'{status}: trap in {trap_frame(value.get("diagnostic"))}'
    if status in {'unsupported-compiler', 'compiler-failure', 'syntax-rejected'}:
        detail = value.get('diagnostic') or panic(row) or ''
        return f'{status}: {normalize(detail.splitlines()[0] if detail else "no diagnostic")}'
    if status == 'fail-async':
        lines = [line for line in value.get('stdout', '').splitlines() if line.startswith(ASYNC_FAIL)]
        message = lines[0][len(ASYNC_FAIL):] if lines else ''
        assertion = ASSERTION.search(message)
        return f'{status}: {normalize(assertion[0] if assertion else message)}'
    if status in {'runtime-failure', 'harness-setup-failure', 'fail-error-type'}:
        message = value.get('message')
        if message is None:
            detail = 'no message recorded'
        else:
            assertion = ASSERTION.search(message) if value.get('error_type') == 'Test262Error' else None
            detail = normalize(assertion[0] if assertion else message) or 'empty message'
        return f'{status}: {value.get("error_type") or "non-error value"}: {detail}'
    return status


def directory(path):
    parts = path.split('/')
    return '/'.join(parts[:3] if parts[0] in {'built-ins', 'language', 'annexB'} else parts[:2])


def cluster(rows):
    clusters = defaultdict(list)
    for row in rows:
        if row['status'] != 'pass':
            clusters[signature(row)].append(row)
    result = []
    for key, members in clusters.items():
        files = {row['path'] for row in members}
        features = Counter(feature for path in files for feature in
                           next(row for row in members if row['path'] == path).get('features', []))
        result.append({
            'signature': key,
            'status': members[0]['status'],
            'variants': len(members),
            'files': len(files),
            'work_groups': dict(Counter(row.get('work_group') for row in members).most_common()),
            'directories': dict(Counter(directory(path) for path in files).most_common(8)),
            'features': dict(features.most_common(8)),
            'examples': sorted(files)[:5],
            'messages': [message for message, _ in Counter(
                outcome(row).get('message') for row in members if outcome(row).get('message')
            ).most_common(3)],
            'members': sorted([row['path'], row['mode']] for row in members),
        })
    return sorted(result, key=lambda c: (-c['variants'], c['signature']))


def markdown(clusters, rows, top):
    statuses = Counter(row['status'] for row in rows)
    failing = len(rows) - statuses['pass']
    lines = [f'# Test262 failure clusters', '',
             f'{len(rows):,} variants: {statuses["pass"]:,} pass, {failing:,} fail, '
             f'{len(clusters):,} signatures.', '',
             '| Status | Variants |', '| --- | ---: |']
    lines += [f'| {status} | {count:,} |' for status, count in statuses.most_common()]
    covered = 0
    lines += ['', '| # | Variants | Files | Cumulative | Signature | Groups | Directories |',
              '| ---: | ---: | ---: | ---: | --- | --- | --- |']
    for index, item in enumerate(clusters[:top], 1):
        covered += item['variants']
        groups = ', '.join(f'{group} {count}' for group, count in list(item['work_groups'].items())[:3])
        directories = ', '.join(f'{name} {count}' for name, count in list(item['directories'].items())[:3])
        text = item['signature'].replace('|', '\\|')
        lines.append(f'| {index} | {item["variants"]:,} | {item["files"]:,} | {covered / max(failing, 1):.1%} '
                     f'| {text} | {groups} | {directories} |')
    return '\n'.join(lines) + '\n'


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('report', type=Path, help='runner output directory containing results.jsonl')
    parser.add_argument('--output', type=Path, help='directory for clusters.json and clusters.md (default: report)')
    parser.add_argument('--top', type=int, default=150, help='clusters listed in clusters.md')
    args = parser.parse_args()
    with (args.report / 'results.jsonl').open() as source:
        rows = [json.loads(line) for line in source]
    clusters = cluster(rows)
    output = args.output or args.report
    output.mkdir(parents=True, exist_ok=True)
    (output / 'clusters.json').write_text(json.dumps(clusters, indent=1) + '\n')
    (output / 'clusters.md').write_text(markdown(clusters, rows, args.top))
    print(f'{len(clusters)} signatures; wrote {output / "clusters.md"} and clusters.json')


if __name__ == '__main__':
    main()
