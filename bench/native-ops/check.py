#!/usr/bin/env python3
"""Run exact Node-produced regressions in every execution mode, private caches."""
import argparse, os, subprocess
from pathlib import Path
p = argparse.ArgumentParser(); p.add_argument('--binary', required=True); p.add_argument('--label', required=True); p.add_argument('files', nargs='+'); a = p.parse_args()
for mode in ['native', 'tiered', 'interp']:
 for f in a.files:
  cache = Path('target/native-ops/check-cache') / a.label / mode / Path(f).stem
  cache.mkdir(parents=True, exist_ok=True); cache.chmod(0o700)
  env = dict(os.environ, FERROSCRIPT_CACHE_DIR=str(cache.resolve()))
  args = [str(Path(a.binary).resolve()), 'run']
  if mode != 'native':
   args += ['--tiered']; env['FERROSCRIPT_TIER_THRESHOLD'] = '2' if mode == 'tiered' else 'inf'
  if mode == 'tiered': env['FERROSCRIPT_TIER_DETERMINISTIC'] = '1'
  r = subprocess.run(['timeout', '180'] + args + [f], env=env, capture_output=True, text=True)
  expected = Path(f).with_suffix('.stdout').read_text()
  if r.returncode or r.stdout != expected:
   print(mode, f, r.returncode, repr(r.stdout), r.stderr, flush=True); raise SystemExit(1)
  print(mode, f, 'PASS', flush=True)
