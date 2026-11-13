#!/usr/bin/env python3
"""Retain raw evidence as deterministic, reviewable chunks below 30 KiB."""
import argparse,gzip,hashlib,json
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('files',nargs='+');p.add_argument('--out',type=Path,default=Path('docs/interp-block-scopes'));a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
for name in a.files:
 source=Path(name);parts=[]
 def split(lines):
  data=gzip.compress(b''.join(lines),mtime=0)
  if len(data)>30000:
   if len(lines)>1:
    mid=len(lines)//2;split(lines[:mid]);split(lines[mid:])
   else:
    raw=lines[0];mid=len(raw)//2;split([raw[:mid]]);split([raw[mid:]])
   return
  parts.append(data)
 split(source.read_bytes().splitlines(keepends=True))
 for stale in [a.out/(source.name+'.gz'),*a.out.glob(source.name+'.part*.gz')]:
  if stale.exists():stale.unlink()
 for i,data in enumerate(parts):
  suffix=f'.part{i+1:02}' if len(parts)>1 else ''
  dest=a.out/(source.name+suffix+'.gz');dest.write_bytes(data)
 print(json.dumps(dict(source=str(source),sha256=hashlib.sha256(source.read_bytes()).hexdigest(),chunks=len(parts),compressed_bytes=sum(map(len,parts)))))
