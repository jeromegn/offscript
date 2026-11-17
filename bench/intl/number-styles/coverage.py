#!/usr/bin/env python3
"""Check unit-data fallback completeness, without importing an external test suite.
The default binary checks every compound/length at all configured default tags.
The all-locale binary checks every simple unit/length at every CLDR unit tag.
Run in the foreground scope used by the other agent checks.
"""
import argparse
import hashlib
import json
import pathlib
import re
import runpy
import subprocess
import tempfile
import time
import zipfile

root = pathlib.Path(__file__).resolve().parents[3]
source = runpy.run_path(str(root / 'scripts/generate-intl-number-data.py'))
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--default', required=True)
parser.add_argument('--all', required=True)
parser.add_argument('--archive', type=pathlib.Path, default=pathlib.Path.home() / '.cache/ferroscript' / f'cldr-{source["VERSION"]}-json-full.zip')
parser.add_argument('--out', type=pathlib.Path, required=True)
args = parser.parse_args()
assert hashlib.sha256(args.archive.read_bytes()).hexdigest() == source['SHA256']
with zipfile.ZipFile(args.archive) as archive:
    all_tags = sorted({n.split('/')[2] for n in archive.namelist()
                       if n.startswith('cldr-units-full/main/') and n.endswith('/units.json')})
build = (root / 'crates/intl-host/build.rs').read_text()
default_tags = re.search(r'const DEFAULT_LOCALES: &str = "(.*?)";', build, re.S)[1].replace('\\\n', '')
default_tags = [tag.strip() for tag in default_tags.split(',')]
results = {}
with tempfile.TemporaryDirectory(dir=root / 'target', prefix='intl-unit-coverage-') as directory:
    for mode, binary, tags, compounds in [('default', args.default, default_tags, True), ('all', args.all, all_tags, False)]:
        script = pathlib.Path(directory) / f'{mode}.js'
        script.write_text('const units=' + json.dumps(source['UNITS']) + ';\nconst locales=' + json.dumps(tags) + ''';
let count=0,errors=0;
for(const locale of locales) for(const numerator of units) for(const denominator of ''' + ('units' if compounds else '[null]') + ''') for(const unitDisplay of ['short','narrow','long']) {
 const unit=denominator?numerator+'-per-'+denominator:numerator;
 try { const f=new Intl.NumberFormat(locale,{style:'unit',unit,unitDisplay});f.format(1);f.format(2);f.formatRange(1,2);count++; }
 catch(e){if(errors++<12)print(JSON.stringify([locale,unit,unitDisplay,e.name,e.message]));}
}
print(JSON.stringify({locales:locales.length,count,errors}));
if(errors)throw new Error('unit coverage failures');
''')
        start = time.monotonic()
        completed = subprocess.run([binary, 'run', str(script)], capture_output=True, text=True, timeout=600)
        if completed.returncode:
            raise RuntimeError(completed.stdout + completed.stderr)
        results[mode] = json.loads(completed.stdout.splitlines()[-1])
        results[mode]['seconds'] = round(time.monotonic() - start, 3)
        print(mode, results[mode], flush=True)
args.out.write_text(json.dumps(results, indent=2) + '\n')
