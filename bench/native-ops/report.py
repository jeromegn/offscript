#!/usr/bin/env python3
"""Median warm N minus 0, plus directly comparable page totals."""
import argparse,json,statistics
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('files',nargs='+');a=p.parse_args()
groups={}
for f in a.files:
 for line in Path(f).read_text().splitlines():
  r=json.loads(line)
  if r['returncode'] or r['instructions'] is None: print('ERROR',r['label'],r['mode'],r['file']);continue
  if r['rep']<0:continue
  key=(r['label'],r['mode'],Path(r['file']).name)
  groups.setdefault(key,[]).append(r['instructions'])
for (label,mode,f),values in groups.items():
 n=statistics.median(values)
 if f.endswith('.n.js'):
  zero=groups.get((label,mode,f.replace('.n.js','.0.js')))
  if not zero: continue
  z=statistics.median(zero)
  n-=z
  if f.startswith(('encode-','scan-','fill-','hex-','length.')):n/=262144
 elif f!='page.js':continue
 print(label,mode,f,round(n,4))
