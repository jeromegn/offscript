#!/usr/bin/env python3
"""Repeat the three branches' browser-free selections using their original shims.
Fetch WPT 33926aca0f4313541f0ac5d67d4a4ab949d50b16 under target/ first.
No external source is embedded in this driver.
"""
import argparse, json, pathlib, subprocess, sys
p = argparse.ArgumentParser()
p.add_argument('group', choices=['url', 'streams', 'encoding', 'global'])
a = p.parse_args()
root = pathlib.Path('target/web-platform/conformance')
root.mkdir(parents=True, exist_ok=True)
def run(*args):
    subprocess.run([sys.executable, *map(str, args)], check=True)
def total(paths):
    rows = []
    for path in paths:
        data = json.loads(path.read_text())
        rows.extend(data if isinstance(data, list) else [data])
    result = {key: sum(r.get(key, 0) for r in rows) for key in ['passed', 'failed', 'registered', 'pending', 'skipped']}
    result['files'] = len(rows)
    result['incomplete_files'] = sum(bool(r.get('error') or r.get('timeout')) for r in rows)
    (root / (a.group + '-summary.json')).write_text(json.dumps(result, indent=2) + '\n')
    print(a.group, json.dumps(result), flush=True)
if a.group == 'url':
    run('benchmarks/web-url/conformance.py')
    run('benchmarks/web-url/pattern.py')
    run('benchmarks/web-url/wpt.py')
    run('benchmarks/web-url/wpt.py', '--pattern')
    total([pathlib.Path('target/web-url/wpt') / (name + '-offscript-result.json') for name in ['urltestdata', 'setters_tests', 'toascii', 'percent-encoding', 'IdnaTestV2', 'urlpattern']])
elif a.group in ['streams', 'encoding']:
    base = pathlib.Path('target/web-streams/wpt')
    if a.group == 'streams':
        excluded = ['idlharness', '/crashtests/', '/transferable/', 'owning-', 'garbage-collection', 'non-transferable-buffers']
        paths = [p.relative_to(base) for p in sorted((base / 'streams').rglob('*.any.js')) if not any(s in str(p) for s in excluded)]
    else:
        paths = [p.relative_to(base) for p in sorted((base / 'encoding/streams').glob('*.any.js'))]
    out = root / a.group
    run('benchmarks/web-streams/wpt.py', *paths, '--out', out)
    total([out / 'results.json'])
else:
    base = pathlib.Path('target/web-global/wpt')
    groups = {
        'self': [base / 'workers/interfaces/WorkerGlobalScope/self.any.js'],
        'errors': [base / 'html/webappapis/scripting/events/event-handler-processing-algorithm-error' / name for name in ['workerglobalscope-synthetic-event.worker.js', 'workerglobalscope-synthetic-errorevent.worker.js', 'workerglobalscope-runtime-error.worker.js']] + [base / 'html/webappapis/scripting/processing-model-2/unhandled-promise-rejections/promise-rejection-event-constructor.html'],
        'timers': sorted((base / 'html/webappapis/timers').glob('*.any.js')),
        'performance': [base / 'hr-time' / name for name in ['basic.any.js', 'monotonic-clock.any.js']],
        'navigator': [base / 'html/webappapis/system-state-and-capabilities/the-navigator-object/navigator.any.js'],
        'messaging': [p for p in sorted((base / 'webmessaging').glob('*.any.js')) if p.name not in ['Channel_postMessage_Blob.any.js', 'MessageEvent-trusted.any.js']] + [base / 'webmessaging/message-channels' / name for name in ['basics.any.js', 'close.any.js', 'dictionary-transferrable.any.js', 'historical.any.js', 'implied-start.any.js', 'no-start.any.js']],
        'trusted': [base / 'webmessaging/MessageEvent-trusted.any.js'],
    }
    outputs = []
    for name, paths in groups.items():
        out = root / ('global-' + name + '.json')
        extra = ['--filter', 'userAgent type'] if name == 'navigator' else ['--filter', 'With a MessageChannel'] if name == 'trusted' else []
        run('benchmarks/web-global/wpt.py', *paths, '--out', out, *extra)
        outputs.append(out)
    total(outputs)
