#!/usr/bin/env python3
"""Prepare complete classic scripts for embedding::independent_tests' probe.

Uses the benchmark recipes and already fetched local sources. Template literal
fragments (input-begin through input-end) form one script; all other parts retain
their order and CJS wrappers. No compiler or benchmark source is rewritten.
"""
import argparse
import json
from pathlib import Path

import bench


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--sources', type=Path, required=True)
    parser.add_argument('--output', type=Path, default=bench.ROOT / 'target/independent-corpus')
    parser.add_argument('cases', nargs='+')
    args = parser.parse_args()
    for name in args.cases:
        workload = bench.Workload(bench.BENCH / 'workloads' / name)
        output = (args.output / name).resolve()
        output.mkdir(parents=True, exist_ok=True)
        parts = [(bench.BENCH / 'lib/prelude.js').read_text() + '\nvar __bench_t0 = __bench_now();\n']
        fragments = []
        for part in workload.spec['parts']:
            part = {'file': part} if isinstance(part, str) else part
            text = bench.resolve_part_path(workload, part['file'], args.sources / name).read_text()
            if part.get('cut'):
                text = text[:text.rindex(part['cut'])]
            for old, new in part.get('replace', []):
                assert old in text
                text = text.replace(old, new)
            if part.get('wrap') == 'cjs':
                text = (f'var {part["as"]} = (function () {{ var module = {{ exports: {{}} }}, exports = module.exports;\n'
                        f'{text}\n;return module.exports; }}).call(this);\n')
            elif part.get('wrap') == 'iife':
                text = f'(function () {{\n{text}\n}}).call(this);\n'
            if not text.endswith('\n'):
                text += '\n'
            if part['file'].endswith('-begin.js') or fragments:
                fragments.append(text)
                if part['file'].endswith('-end.js'):
                    parts.append(''.join(fragments))
                    fragments.clear()
            else:
                parts.append(text)
        assert not fragments
        driver = bench.DRIVER_ASYNC if workload.is_async else bench.DRIVER_SYNC
        # Log the JS error as well as the Wasm exception in manual probes.
        parts.append('try {\n' + driver.replace('__BENCH_ITERATIONS__', '1') +
                     '\n} catch (e) { print("INDEPENDENT_ERROR " + e + "\\n" + e.stack); throw e; }')
        paths = []
        for index, text in enumerate(parts):
            path = output / f'{index:02}.js'
            path.write_text(text)
            paths.append(str(path))
        (output / 'parts.json').write_text(json.dumps(paths, indent=2) + '\n')
        (output / 'combined.js').write_text(bench.assemble(workload, 1, args.sources / name))
        print(output / 'parts.json')


if __name__ == '__main__':
    main()
