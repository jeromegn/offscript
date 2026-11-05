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
    args = parser.parse_args()
    census = json.loads(args.census.read_text())
    native = {row['name']: row for row in json.loads(args.native.read_text())['rows']}
    helpers = census['helpers']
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
        rows.append(dict(name=name, kind=kind, owner=helper['owner'],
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
