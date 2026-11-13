#!/usr/bin/env python3
"""Post-main-merge encoder/page checks; caller provides the memory scope."""
import argparse,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',required=True);p.add_argument('--baseline',required=True);a=p.parse_args();root=Path('target/interp-scopes')
files=[str(root/'drivers'/('encode-'+name+'.'+count+'.js')) for name in ['ascii-long','ascii-short','mixed-long','mixed-short'] for count in ['n','0']]
subprocess.run(['python3','bench/interp-scopes/measure.py','--binary',a.binary,'--label','merged-encoder','--out',str(root/'merged-encoder.jsonl'),'--reps','3']+files,check=True)
subprocess.run(['python3','bench/interp-scopes/page.py','--before',a.baseline,'--after',a.binary,'--before-label','merged-base-page','--label','merged','--out',str(root/'merged-page.jsonl'),'--reps','30'],check=True)
