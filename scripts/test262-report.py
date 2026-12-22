#!/usr/bin/env python3
"""Verify Test262 shard artifacts and render a comparable JSON/Markdown report."""
import argparse
from collections import Counter, defaultdict
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import sys


def sha256_bytes(data):
    return hashlib.sha256(data).hexdigest()


def sha256_file(path):
    hasher = hashlib.sha256()
    with Path(path).open('rb') as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b''):
            hasher.update(chunk)
    return hasher.hexdigest()


def recorded_snapshot_hash(report, directory, name):
    """Find a report snapshot hash after an Actions artifact relocates it."""
    hashes = report.get('hashes', {})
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


def recorded_binary_hash(report):
    hashes = report.get('hashes', {})
    setting = report.get('settings', {}).get('offscript')
    if setting:
        for candidate in (str(Path(setting).resolve()), os.path.abspath(setting)):
            if candidate in hashes:
                return hashes[candidate]
    matches = {digest for path, digest in hashes.items()
               if Path(path).name == 'offscript'}
    if len(matches) != 1:
        raise ValueError('missing or ambiguous recorded Offscript binary hash')
    return next(iter(matches))


def checked_file(directory, report, name):
    path = directory / name
    if not path.is_file():
        raise ValueError(f'missing {name}')
    actual = sha256_file(path)
    expected = recorded_snapshot_hash(report, directory, name)
    if actual != expected:
        raise ValueError(f'{name} checksum mismatch')
    return actual


def load_report(directory):
    path = directory / 'report.json'
    if not path.is_file():
        raise ValueError(f'missing {path}')
    return json.loads(path.read_text())


def selection_keys(entries):
    result = {}
    for entry in entries:
        path = entry.get('path')
        source_hash = entry.get('sha256')
        modes = entry.get('variants')
        if not isinstance(path, str) or not isinstance(source_hash, str) or not isinstance(modes, list):
            raise ValueError('invalid selection entry')
        for mode in modes:
            key = (path, mode)
            if key in result:
                raise ValueError(f'duplicate selected variant: {path} ({mode})')
            result[key] = source_hash
    return result


def variant_shard(path, count):
    return int(sha256_bytes(path.encode('utf-8')), 16) % count


def read_verified_rows(directory, report):
    result_path = directory / 'results.jsonl'
    if not result_path.is_file():
        raise ValueError('missing results.jsonl')
    raw = result_path.read_bytes()
    if report.get('complete'):
        expected_hash = report.get('results_sha256')
        if not expected_hash or sha256_bytes(raw) != expected_hash:
            raise ValueError('completed results checksum mismatch')
        verified = raw
    else:
        prefix_bytes = report.get('results_bytes')
        expected_hash = report.get('results_sha256')
        if prefix_bytes is None and expected_hash is None:
            verified = b''
        elif (not isinstance(prefix_bytes, int) or isinstance(prefix_bytes, bool) or
              prefix_bytes < 0 or not isinstance(expected_hash, str) or
              len(raw) < prefix_bytes):
            raise ValueError('invalid or truncated result checkpoint')
        else:
            verified = raw[:prefix_bytes]
            if sha256_bytes(verified) != expected_hash:
                raise ValueError('checkpointed results checksum mismatch')
            if verified and not verified.endswith(b'\n'):
                raise ValueError('result checkpoint does not end at a row boundary')
    rows = []
    for line in verified.splitlines():
        try:
            row = json.loads(line)
        except (UnicodeDecodeError, json.JSONDecodeError) as error:
            raise ValueError('invalid result row in verified prefix') from error
        rows.append(row)
    return rows


def validate_manifest(directory):
    report = load_report(directory)
    if not report.get('complete') or not report.get('settings', {}).get('inventory_only'):
        raise ValueError('manifest must be a complete inventory-only Test262 report')
    if report.get('settings', {}).get('engines') != ['offscript']:
        raise ValueError('manifest must select Offscript only')
    if report.get('settings', {}).get('adapter') != 'structured':
        raise ValueError('manifest must use the structured adapter')
    for name in ('runner.py', 'test262-bootstrap.js', 'selection.json', 'pin.json', 'test262_groups.py', 'inventory.jsonl'):
        checked_file(directory, report, name)
    pin = json.loads((directory / 'pin.json').read_text())
    if pin != report.get('pin'):
        raise ValueError('manifest pin snapshot disagrees with report')
    if report.get('adapter_bootstrap_sha256') != recorded_snapshot_hash(report, directory, 'test262-bootstrap.js'):
        raise ValueError('manifest adapter bootstrap provenance mismatch')
    selection = json.loads((directory / 'selection.json').read_text())
    keys = selection_keys(selection)
    variants = sum(len(entry['variants']) for entry in selection)
    if len(selection) != report.get('selected_files') or variants != report.get('selected_variants_per_engine'):
        raise ValueError('manifest selection disagrees with recorded denominators')
    return report, selection, keys


def common_settings(manifest_report):
    settings = manifest_report['settings']
    return {key: settings.get(key) for key in (
        'adapter', 'engines', 'scopes', 'sample_per_group', 'seed', 'timeout',
        'group', 'path', 'jobs')}


def discover_shards(root):
    if not root.exists():
        return []
    if root.is_file() and root.name == 'report.json':
        return [root.parent]
    if root.is_dir() and (root / 'report.json').is_file():
        return [root]
    return sorted({path.parent for path in root.rglob('report.json')})


def validate_shard(directory, manifest_report, selection, expected_keys, shard_count,
                   expected_binary_hash, manifest_snapshot_hashes):
    report = load_report(directory)
    settings = report.get('settings', {})
    shard_index = settings.get('shard_index')
    if not isinstance(shard_index, int) or isinstance(shard_index, bool) or not 0 <= shard_index < shard_count:
        raise ValueError('invalid shard index')
    if settings.get('shard_count') != shard_count:
        raise ValueError('shard count mismatch')
    for key, value in common_settings(manifest_report).items():
        if settings.get(key) != value:
            raise ValueError(f'settings mismatch for {key}')
    if report.get('pin') != manifest_report.get('pin'):
        raise ValueError('Test262 pin mismatch')
    if report.get('adapter_sha256') != manifest_report.get('adapter_sha256'):
        raise ValueError('adapter implementation hash mismatch')
    if report.get('adapter_bootstrap_sha256') != manifest_report.get('adapter_bootstrap_sha256'):
        raise ValueError('adapter bootstrap hash mismatch')
    if report.get('harness_hashes') != manifest_report.get('harness_hashes'):
        raise ValueError('harness hashes mismatch')
    for name in ('runner.py', 'test262-bootstrap.js', 'selection.json', 'pin.json', 'test262_groups.py'):
        checked_file(directory, report, name)
    pin = json.loads((directory / 'pin.json').read_text())
    if pin != report.get('pin'):
        raise ValueError('shard pin snapshot disagrees with report')
    for name, digest in manifest_snapshot_hashes.items():
        if recorded_snapshot_hash(report, directory, name) != digest:
            raise ValueError(f'shard snapshot differs from manifest: {name}')
    binary_hash = recorded_binary_hash(report)
    if binary_hash != expected_binary_hash:
        raise ValueError('shard used a different Offscript binary')
    shard_selection = json.loads((directory / 'selection.json').read_text())
    expected_selection = [entry for entry in selection
                          if variant_shard(entry['path'], shard_count) == shard_index]
    actual_keys = selection_keys(shard_selection)
    expected_shard_keys = {(path, mode): digest for (path, mode), digest in expected_keys.items()
                           if variant_shard(path, shard_count) == shard_index}
    if actual_keys != expected_shard_keys:
        raise ValueError('shard selection does not match deterministic manifest partition')
    if len(shard_selection) != report.get('selected_files'):
        raise ValueError('shard file denominator mismatch')
    expected_variants = sum(len(entry['variants']) for entry in expected_selection)
    if expected_variants != report.get('selected_variants_per_engine'):
        raise ValueError('shard variant denominator mismatch')
    rows = read_verified_rows(directory, report)
    found = {}
    for row in rows:
        key = (row.get('path'), row.get('mode'))
        if key in found:
            raise ValueError(f'duplicate result variant: {key}')
        if key not in expected_shard_keys:
            raise ValueError(f'unselected result variant: {key}')
        if row.get('engine') != 'offscript' or row.get('source_sha256') != expected_shard_keys[key]:
            raise ValueError(f'result provenance mismatch: {key}')
        if not isinstance(row.get('status'), str) or not row['status']:
            raise ValueError(f'invalid status for {key}')
        found[key] = row
    if report.get('complete') and set(found) != set(expected_shard_keys):
        raise ValueError('completed shard is missing result variants')
    engine = report.get('engines', {}).get('offscript')
    if report.get('complete') and (not engine or engine.get('variants') != len(found)):
        raise ValueError('completed shard summary denominator mismatch')
    if engine and engine.get('statuses') is not None:
        counts = dict(Counter(row['status'] for row in rows))
        if counts != engine['statuses']:
            raise ValueError('shard status totals disagree with verified results')
    return shard_index, report, rows, found


def compare_reports(current, baseline):
    baseline_identity = {
        'baseline_source_revision': baseline.get('source_revision'),
        'baseline_binary_sha256': baseline.get('binary_sha256'),
    }
    if not baseline.get('complete'):
        return {'comparable': False, 'reason': 'baseline report is incomplete', **baseline_identity}
    if not current.get('complete'):
        return {'comparable': False, 'reason': 'current report is incomplete', **baseline_identity}
    for key in ('test262_revision', 'archive_sha256', 'selection_sha256',
                'adapter_sha256', 'adapter_bootstrap_sha256', 'harness_hashes', 'timeout', 'scopes',
                'sample_per_group', 'seed'):
        if current.get(key) != baseline.get(key):
            return {'comparable': False, 'reason': f'{key} differs', **baseline_identity}
    current_statuses = current.get('statuses', {})
    baseline_statuses = baseline.get('statuses', {})
    deltas = {status: current_statuses.get(status, 0) - baseline_statuses.get(status, 0)
              for status in sorted(set(current_statuses) | set(baseline_statuses))}
    return {
        'comparable': True,
        **baseline_identity,
        'status_deltas': deltas,
        'pass_delta': deltas.get('pass', 0),
    }


def count_files_with_all_pass(observed, selection):
    """Count files whose every selected variant has a verified passing row."""
    expected_per_file = {entry['path']: len(entry['variants']) for entry in selection}
    observed_per_file = Counter()
    passing_per_file = Counter()
    for (path, _mode), row in observed.items():
        observed_per_file[path] += 1
        if row.get('status') == 'pass':
            passing_per_file[path] += 1
    return sum(observed_per_file[path] == expected_count and
               passing_per_file[path] == expected_count
               for path, expected_count in expected_per_file.items())


def aggregate(manifest_dir, shard_dirs, provenance_path, binary_path, source_revision,
              shard_count, output_path, markdown_path, baseline_path=None):
    manifest_dir = Path(manifest_dir)
    manifest_report, selection, expected_keys = validate_manifest(manifest_dir)
    provenance = json.loads(Path(provenance_path).read_text())
    binary_hash = sha256_file(binary_path)
    if provenance.get('source_revision') != source_revision:
        raise ValueError('build provenance source revision mismatch')
    if provenance.get('binary_sha256') != binary_hash:
        raise ValueError('build artifact hash mismatch')
    if provenance.get('profile') != 'test262':
        raise ValueError('binary was not built with the dedicated test262 profile')
    if provenance.get('rust_toolchain') != '1.100.0':
        raise ValueError('binary was not built with the pinned Rust toolchain')
    manifest_settings = manifest_report['settings']
    inventory_hash = recorded_snapshot_hash(manifest_report, manifest_dir, 'inventory.jsonl')
    manifest_snapshot_hashes = {
        'runner.py': recorded_snapshot_hash(manifest_report, manifest_dir, 'runner.py'),
        'test262-bootstrap.js': recorded_snapshot_hash(manifest_report, manifest_dir, 'test262-bootstrap.js'),
        'pin.json': recorded_snapshot_hash(manifest_report, manifest_dir, 'pin.json'),
        'test262_groups.py': recorded_snapshot_hash(manifest_report, manifest_dir, 'test262_groups.py'),
        'inventory.jsonl': inventory_hash,
    }
    directories = []
    for candidate in shard_dirs:
        directories.extend(discover_shards(Path(candidate)))
    valid_by_index = {}
    errors = []
    duplicate_indices = set()
    for directory in directories:
        try:
            index, report, rows, found = validate_shard(
                directory, manifest_report, selection, expected_keys, shard_count,
                binary_hash, manifest_snapshot_hashes)
            if index in valid_by_index:
                duplicate_indices.add(index)
                errors.append(f'shard index {index} appears more than once')
            else:
                valid_by_index[index] = {'directory': str(directory), 'report': report,
                                         'rows': rows, 'found': found}
        except Exception as error:
            errors.append(f'{directory}: {error}')
    for index in duplicate_indices:
        valid_by_index.pop(index, None)

    observed = {}
    status_counts = Counter()
    scope_counts = defaultdict(Counter)
    phase_counts = defaultdict(Counter)
    incomplete_shards = []
    for index, shard in sorted(valid_by_index.items()):
        if not shard['report'].get('complete'):
            incomplete_shards.append(index)
        for key, row in shard['found'].items():
            if key in observed:
                errors.append(f'duplicate observed variant across shards: {key}')
                continue
            observed[key] = row
            status_counts[row['status']] += 1
            scope_counts[row.get('scope', 'unknown')][row['status']] += 1
            phase = (row.get('negative') or {}).get('phase', 'positive')
            phase_counts[phase][row['status']] += 1

    expected_shards = set(range(shard_count))
    missing_shards = sorted(expected_shards - set(valid_by_index))
    missing_variants = sorted(set(expected_keys) - set(observed))
    complete = (not missing_shards and not incomplete_shards and not errors and
                len(observed) == len(expected_keys))
    files_all_pass = count_files_with_all_pass(observed, selection)
    observed_by_file = defaultdict(list)
    for key, row in observed.items():
        observed_by_file[key[0]].append(row)

    result = {
        'schema': 1,
        'complete': complete,
        'recorded_utc': datetime.now(timezone.utc).isoformat(),
        'source_revision': source_revision,
        'binary_sha256': binary_hash,
        'profile': 'test262',
        'rust_toolchain': provenance['rust_toolchain'],
        'build_os': provenance.get('build_os'),
        'architecture': provenance.get('architecture'),
        'target': provenance.get('target'),
        'test262_revision': manifest_report['pin']['revision'],
        'archive_sha256': manifest_report['pin']['archive_sha256'],
        'selection_sha256': sha256_file(manifest_dir / 'selection.json'),
        'inventory_sha256': sha256_file(manifest_dir / 'inventory.jsonl'),
        'adapter_sha256': manifest_report.get('adapter_sha256'),
        'adapter_bootstrap_sha256': manifest_report.get('adapter_bootstrap_sha256'),
        'harness_hashes': manifest_report.get('harness_hashes'),
        'adapter': manifest_settings.get('adapter'),
        'engines': manifest_settings.get('engines'),
        'scopes': manifest_settings.get('scopes'),
        'sample_per_group': manifest_settings.get('sample_per_group'),
        'seed': manifest_settings.get('seed'),
        'timeout': manifest_settings.get('timeout'),
        'shard_count': shard_count,
        'expected_files': len(selection),
        'expected_variants': len(expected_keys),
        'observed_files': len(observed_by_file),
        'observed_variants': len(observed),
        'missing_variants': len(missing_variants),
        'files_all_observed_variants_pass': files_all_pass,
        'statuses': dict(sorted(status_counts.items())),
        'scope_breakdown': {key: dict(sorted(value.items())) for key, value in sorted(scope_counts.items())},
        'phase_breakdown': {key: dict(sorted(value.items())) for key, value in sorted(phase_counts.items())},
        'missing_shards': missing_shards,
        'incomplete_shards': sorted(incomplete_shards),
        'errors': errors,
        'metadata_error_files': len(manifest_report.get('inventory_metadata_errors', [])),
        'limitations': [
            'Offscript-only structured adapter; QuickJS was not run.',
            'Module loading and advanced host hooks remain adapter blockers and are reported, not passed.',
            'Status totals are a compatibility snapshot for this pinned inventory and adapter, not an ECMAScript specification percentage.',
        ],
    }
    if baseline_path:
        baseline = json.loads(Path(baseline_path).read_text())
        result['comparison'] = compare_reports(result, baseline)
    output_path = Path(output_path)
    markdown_path = Path(markdown_path)
    output_path.parent.mkdir(parents=True, exist_ok=True)
    markdown_path.parent.mkdir(parents=True, exist_ok=True)
    output_path.write_text(json.dumps(result, indent=2, sort_keys=True) + '\n')
    markdown_path.write_text(render_markdown(result))
    return result


def render_markdown(report):
    status_label = 'COMPLETE' if report['complete'] else 'INCOMPLETE — missing results are not treated as passes'
    selection_label = ('all selected tests (no sampling)' if report.get('sample_per_group') == 0 else
                       f"stratified sample (cap {report.get('sample_per_group')} per category/negative-phase stratum)")
    lines = [
        '# Offscript Test262',
        '',
        f'**{status_label}**',
        '',
        f"Source `{report['source_revision']}` · Test262 `{report['test262_revision']}` · Offscript only · structured adapter",
        '',
        f'**Selection:** {selection_label}.',
        '',
        (f"Observed **{report['observed_variants']:,}/{report['expected_variants']:,}** variants "
         f"across {report['observed_files']:,}/{report['expected_files']:,} selected files; "
         f"{report['missing_variants']:,} variants lack verified results."),
        '',
        '| Status | Variants |',
        '| --- | ---: |',
    ]
    lines.extend(f'| {name} | {count:,} |' for name, count in sorted(report['statuses'].items()))
    lines.extend([
        '',
        '| Scope | Status counts |',
        '| --- | --- |',
    ])
    for scope, counts in report['scope_breakdown'].items():
        lines.append(f"| {scope} | " + ', '.join(f'{name}: {count:,}' for name, count in sorted(counts.items())) + ' |')
    lines.extend([
        '',
        '## Provenance',
        '',
        f"- Binary SHA-256: `{report['binary_sha256']}`",
        f"- Build: Rust {report['rust_toolchain']} · {report.get('build_os')} / {report.get('architecture')} · target `{report.get('target')}`",
        f"- Test262 archive SHA-256: `{report['archive_sha256']}`",
        f"- Selection SHA-256: `{report['selection_sha256']}`",
        f"- Adapter SHA-256: `{report['adapter_sha256']}`",
        f"- Adapter bootstrap SHA-256: `{report['adapter_bootstrap_sha256']}`",
        f"- Harness scripts: {len(report.get('harness_hashes') or {})} verified",
        f"- Scope: {', '.join(report['scopes'] or [])}",
        f"- Timeout: {report['timeout']} s per process phase; shards: {report['shard_count']}",
        f"- Sampling cap: {report['sample_per_group']} per category/negative-phase stratum; seed: `{report['seed']}`",
    ])
    if report['missing_shards']:
        lines.extend(['', f"Missing shards: {', '.join(map(str, report['missing_shards']))}."])
    if report['incomplete_shards']:
        lines.extend(['', f"Incomplete shards: {', '.join(map(str, report['incomplete_shards']))}."])
    if report['errors']:
        lines.extend(['', '## Artifact errors', ''])
        lines.extend(f'- {error}' for error in report['errors'])
    comparison = report.get('comparison')
    if comparison:
        lines.extend(['', '## Commit comparison', ''])
        if comparison.get('comparable'):
            lines.append(f"Compared with `{comparison['baseline_source_revision']}` (pass delta: {comparison['pass_delta']:+,}).")
            lines.extend(['', '| Status | Delta |', '| --- | ---: |'])
            lines.extend(f"| {status} | {delta:+,} |" for status, delta in sorted(comparison['status_deltas'].items()))
        else:
            lines.append(f"Comparison unavailable: {comparison.get('reason', 'incompatible reports')}.")
            if comparison.get('baseline_source_revision'):
                lines.append(f"Selected baseline source: `{comparison['baseline_source_revision']}`.")
    lines.extend(['', '## Limits', ''])
    lines.extend(f'- {item}' for item in report['limitations'])
    if report['metadata_error_files']:
        lines.append(f"- {report['metadata_error_files']} inventory entries have metadata errors and are excluded from the selected scope totals.")
    return '\n'.join(lines) + '\n'


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--manifest', type=Path, required=True)
    parser.add_argument('--shard-root', type=Path, action='append', required=True)
    parser.add_argument('--shard-count', type=int, required=True)
    parser.add_argument('--provenance', type=Path, required=True)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--source-revision', required=True)
    parser.add_argument('--output-json', type=Path, required=True)
    parser.add_argument('--output-markdown', type=Path, required=True)
    parser.add_argument('--baseline', type=Path)
    parser.add_argument('--fail-incomplete', action='store_true')
    args = parser.parse_args(argv)
    if args.shard_count < 1:
        parser.error('--shard-count must be positive')
    report = aggregate(args.manifest, args.shard_root, args.provenance, args.binary,
                       args.source_revision, args.shard_count,
                       args.output_json, args.output_markdown, args.baseline)
    print(f"{'COMPLETE' if report['complete'] else 'INCOMPLETE'}: "
          f"{report['observed_variants']}/{report['expected_variants']} variants; "
          f"report: {args.output_json}")
    if args.fail_incomplete and not report['complete']:
        return 2
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
