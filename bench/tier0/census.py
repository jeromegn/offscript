#!/usr/bin/env python3
"""Join exact native/Wasm function sizes to direct-body oxc blockers.

Rows with several blockers contribute to inclusive weights but are released
only when the whole blocker set is supported. Children never inherit their
parent's byte sizes. Unattributed code stays explicitly separate.
"""
import argparse
import collections
import json
import re
from pathlib import Path


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--source', type=Path, required=True)
    p.add_argument('--census', type=Path, required=True)
    p.add_argument('--native', type=Path, required=True)
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--source-rows', type=Path, help='reuse oxc rows for the same source in an eager census')
    p.add_argument('--eager', action='store_true', help='all source functions were eagerly compiled')
    p.add_argument('--start', type=int, default=0)
    p.add_argument('--end', type=int, default=2**32-1)
    a = p.parse_args()
    census = json.loads(a.census.read_text())
    if a.source_rows:
        source_rows = json.loads(a.source_rows.read_text())
        assert source_rows['scripts'] == census['scripts'], 'source identities differ'
        census['coverage'] = source_rows['coverage']
    native = json.loads(a.native.read_text())
    source = a.source.read_text()
    # Convert only descriptor positions, not a multi-million-element mirror.
    needed = {v for _, _, left, right in census['origins'] for v in (left, right)}
    positions = {}
    units = byte = 0
    for ch in source:
        if units in needed: positions[units] = byte
        units += 2 if ord(ch) > 0xffff else 1
        byte += len(ch.encode())
    positions[units] = byte
    assert len(census['scripts']) == 1, 'use one combined script for byte offsets'
    origins = {name: (positions[left], positions[right]) for name, _, left, right in census['origins']}
    rows = [r for c in census['coverage'] for r in c.get('census', []) if a.start <= r['start'] and r['end'] <= a.end]
    if a.eager:
        for row in rows: row['interpreted'] = False
    classes = {end:(start, ctor) for c in census['coverage'] for start,end,ctor in c.get('classes', [])}
    constructors = {tuple(ctor) for _, ctor in classes.values() if ctor is not None}
    for row in rows:
        if not row['interpreted'] and (row['start'], row['end']) in constructors:
            row['details']['blockers']['class constructor context'] = 1
    synthetic = []
    by_end = collections.defaultdict(list)
    for r in rows:
        r.update(wasm_bytes=0, native_bytes=0, native_functions=0)
        by_end[r['end']].append(r)
    unattributed = []
    outside = []
    for r in native['rows']:
        name = r['name'] or ''
        stem = name.removeprefix('fs_scalar_body_').removeprefix('fs_wide_entry_')
        origin = origins.get(stem)
        if not origin:
            stem = re.sub(r'_split\d+(?:_.*)?$', '', stem)
            origin = origins.get(stem)
        if not origin and stem.startswith('fs_async_'):
            origin = origins.get(re.sub(r'_(?:b\d+(?:_resume)?|settle)$', '', stem.removeprefix('fs_async_')))
        if not origin:
            # Generator continuation suffixes include block/loop labels.
            match = re.search(r'(?:generator|promise)-callback-\d+', stem)
            if match: origin = origins.get(match[0])
        if not origin:
            unattributed.append(r)
            continue
        if origin[1] in classes and origin[0] == classes[origin[1]][0]:
            ctor = classes[origin[1]][1]
            if ctor is None:
                synthetic.append(dict(r, origin=origin))
                continue
            origin = tuple(ctor)
        candidates = [row for row in by_end[origin[1]] if row['start'] >= origin[0]]
        if not candidates:
            outside.append(dict(r, origin=origin))
            continue
        # Method descriptors include a name; oxc starts at the parameters.
        # Chained arrows can share an end: choose the closest enclosing start.
        row = min(candidates, key=lambda row:row['start'] - origin[0])
        for key in ('wasm_bytes', 'native_bytes'): row[key] += r[key]
        row['native_functions'] += 1
    categories = {}
    bundles = {}
    for row in rows:
        if row['interpreted']: continue
        blockers = set(row['details']['blockers'])
        if not blockers: blockers.add(row['reason'])
        row['blockers'] = sorted(blockers)
        for reason in blockers:
            counts = categories.setdefault(reason, dict(functions=0, wasm_bytes=0, native_bytes=0,
                                                        alone_functions=0, alone_wasm_bytes=0, alone_native_bytes=0))
            counts['functions'] += 1
            for key in ('wasm_bytes', 'native_bytes'): counts[key] += row[key]
            if len(blockers) == 1:
                counts['alone_functions'] += 1
                for key in ('wasm_bytes', 'native_bytes'): counts['alone_' + key] += row[key]
        bundle = bundles.setdefault(', '.join(sorted(blockers)), dict(functions=0, wasm_bytes=0, native_bytes=0))
        bundle['functions'] += 1
        for key in ('wasm_bytes', 'native_bytes'): bundle[key] += row[key]
    def total(rs):
        return dict(functions=len(rs), **{key:sum(r[key] for r in rs) for key in ('wasm_bytes','native_bytes')})
    # Creation islands are real native code even when their owner executes as
    # bytecode. Keep their cost visible separately from eagerly compiled bodies.
    creation_helpers = [r for r in native['rows'] if (r['name'] or '').removeprefix('fs_scalar_body_').startswith('tier0_create-')]
    pattern_helpers = [r for r in native['rows'] if (r['name'] or '').removeprefix('fs_scalar_body_').startswith('tier0_pattern-')]
    native_islands = [r for r in native['rows'] if (r['name'] or '').removeprefix('fs_scalar_body_').startswith('tier0_island-')]
    field_initializers = [r for r in native['rows'] if (r['name'] or '').removeprefix('fs_scalar_body_').startswith('tier0_fields-')]
    synthetic_base = [r for r in synthetic if a.start <= r['origin'][0] and r['origin'][1] <= a.end]
    base_with_synthetic = dict(source_functions=len(rows), synthetic_native_functions=len(synthetic_base),
        **{key:sum(r[key] for r in rows) + sum(r[key] for r in synthetic_base) for key in ('wasm_bytes','native_bytes')})
    owners = [r for r in rows if not r['interpreted'] and r['details']['captured_bindings']]
    report = dict(total=total(native['rows']), creation_helpers=total(creation_helpers), pattern_helpers=total(pattern_helpers), native_islands=total(native_islands), field_initializers=total(field_initializers), base=total(rows), base_with_synthetic=base_with_synthetic,
                  captured_owners=dict(total(owners), bindings=sum(r['details']['captured_bindings'] for r in owners)),
                  eager_base=total([r for r in rows if not r['interpreted']]),
                  interpreted_base=total([r for r in rows if r['interpreted']]),
                  unattributed=total(unattributed), outside=total(outside), synthetic_constructors=total(synthetic),
                  categories=dict(sorted(categories.items(), key=lambda kv:-kv[1]['native_bytes'])),
                  bundles=dict(sorted(bundles.items(), key=lambda kv:-kv[1]['native_bytes'])),
                  largest=sorted(rows, key=lambda r:-r['native_bytes'])[:30],
                  unattributed_largest=sorted(unattributed, key=lambda r:-r['native_bytes'])[:30],
                  outside_largest=sorted(outside, key=lambda r:-r['native_bytes'])[:10], rows=rows)
    a.output.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps({k:v for k,v in report.items() if k not in ('rows','largest','unattributed_largest','outside_largest')}, indent=2))


if __name__ == '__main__': main()
