#!/usr/bin/env python3
"""A/B bytecode and first-call emission diagnostics; not runtime perf comparisons."""
import argparse,subprocess
p=argparse.ArgumentParser();p.add_argument('--binary',required=True);p.add_argument('--label',required=True);p.add_argument('--out',required=True);p.add_argument('--reps',type=int,default=3);p.add_argument('files',nargs='+');a=p.parse_args()
for rep in range(a.reps):
 for setting in ['0','1']:
  subprocess.run(['python3','bench/interp-scopes/measure.py','--binary',a.binary,'--label',a.label+'-'+setting,'--slots',setting,'--diagnostic','--out',a.out,'--cpu','29','--modes','interp']+a.files,check=True)
