#!/usr/bin/env python3
"""Deterministic encoder control for background-publication variability."""
import argparse,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--baseline',required=True);p.add_argument('--binary',required=True);a=p.parse_args()
root=Path('target/interp-scopes');files=[str(root/'drivers'/('encode-'+name+'.'+count+'.js')) for name in ['ascii-long','ascii-short','mixed-long','mixed-short'] for count in ['n','0']]
for label,binary,setting in [('base',a.baseline,'0'),('off',a.binary,'0'),('on',a.binary,'1')]:
 subprocess.run(['python3','bench/interp-scopes/measure.py','--binary',binary,'--label','promotion-'+label,'--out',str(root/'promotion.jsonl'),'--slots',setting,'--modes','tiered','--env','FERROSCRIPT_TIER_DETERMINISTIC=1','--reps','3','--cpu','30']+files,check=True)
for setting in ['0','1']:
 subprocess.run(['python3','bench/interp-scopes/measure.py','--binary',a.binary,'--label','encoder-allocation-'+setting,'--out',str(root/'encoder-allocation.jsonl'),'--slots',setting,'--diagnostic','--modes','interp','--cpu','30']+files,check=True)
