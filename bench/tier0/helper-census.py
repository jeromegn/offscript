#!/usr/bin/env python3
"""Attribute actual compiled helper bytes using FERROSCRIPT_TIER_CENSUS metadata.
Join with native-census.py output from the same initial unit. Removed shared
helpers are reported separately; source sites are never counted as native bodies.
"""
import argparse
from collections import defaultdict
import json
from pathlib import Path

KINDS = {0: 'regexp', 1: 'class expression', 2: 'object methods/accessors',
         6: 'suspending creation', 7: 'class declaration', 8: 'suspending declaration',
         11: 'for-in statement', 12: 'class binding declaration',
         13: 'class assignment', 14: 'template object', 255: 'field initializer'}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--census', type=Path, required=True)
    parser.add_argument('--native', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--counts', type=Path, help='optional PROBE_HELPER_COUNTS initial-unit execution report')
    args = parser.parse_args()
    census = json.loads(args.census.read_text())
    native = {row['name']: row for row in json.loads(args.native.read_text())['rows']}
    helpers = census['helpers']
    counts = None if args.counts is None else {row['name']: row['entries'] for row in json.loads(args.counts.read_text())['rows']}
    if counts is not None and not counts.keys() <= native.keys():
        raise ValueError('counter names do not belong to the native artifact')
    origins = {row[0]: row[1:] for row in census['origins']}
    groups = defaultdict(lambda: dict(sites=0, bodies=0, native_bytes=0, wasm_bytes=0))
    rows = []
    seen = set()
    for helper in helpers:
        name = helper['name']
        if name in seen:
            raise ValueError(f'duplicate helper identity: {name}')
        seen.add(name)
        kind = ('binding pattern' if helper['declaration'] is not None else 'function creation')
        if helper['island'] is not None:
            kind = KINDS.get(helper['island'][0], f'island {helper["island"][0]}')
        group = groups[kind]
        group['sites'] += 1
        if name not in native:
            continue
        body = native[name]
        group['bodies'] += 1
        group['native_bytes'] += body['native_bytes']
        group['wasm_bytes'] += body.get('wasm_bytes', 0)
        if counts is not None and name in counts:
            group['entries'] = group.get('entries', 0) + counts[name]
            group['executed_bodies'] = group.get('executed_bodies', 0) + int(counts[name] != 0)
            group['unexecuted_native_bytes'] = group.get('unexecuted_native_bytes', 0) + (body['native_bytes'] if counts[name] == 0 else 0)
        rows.append(dict(name=name, kind=kind, owner=helper['owner'],
                         entries=None if counts is None else counts.get(name),
                         origin=origins.get(name), native_bytes=body['native_bytes'],
                         wasm_bytes=body.get('wasm_bytes')))
    result = dict(groups=dict(sorted(groups.items())),
                  totals={key: sum(group[key] for group in groups.values())
                          for key in ('sites', 'bodies', 'native_bytes', 'wasm_bytes')},
                  rows=sorted(rows, key=lambda row: (-row['native_bytes'], row['name'])))
    args.output.write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps({key: result[key] for key in ('totals', 'groups')}, indent=2))


if __name__ == '__main__':
    main()
