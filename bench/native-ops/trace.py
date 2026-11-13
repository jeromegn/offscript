#!/usr/bin/env python3
"""Find the encoder's largest native backedge, then trace and byte-audit it."""
import argparse,re,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',required=True);p.add_argument('--label',required=True);a=p.parse_args()
cache=Path('target/generic-loop/cache')/a.label/'native/encode-ascii-long.n.js'
for elf in cache.rglob('unit*.cwasm'):
 symbols=subprocess.check_output(['objdump','-t',str(elf)],text=True)
 if '::fs_scalar_body_encode-' not in symbols: continue
 text=subprocess.check_output(['objdump','-d',str(elf)],text=True)
 m=re.search(r'^([0-9a-f]+) <.*::fs_scalar_body_encode-[^>]+>:',text,re.M)
 part=text[m.start():text.index('\n\n',m.start())];base=int(m[1],16)
 branches=[]
 for line in part.splitlines():
  jump=re.search(r'^\s*([0-9a-f]+):.*\bjmp\s+([0-9a-f]+) ',line)
  if jump:
   source,target=(int(v,16) for v in jump.groups())
   if target<source:branches.append((source-target,target-base))
 offset=max(branches)[1];break
else:raise RuntimeError('encoder symbol missing')
out=Path('target/native-ops')/a.label
print('backedge',hex(offset),flush=True)
subprocess.run(['python3','bench/generic-loop/trace.py','--binary',a.binary,'--cache',str(cache),'--file','target/generic-loop/drivers/encode-ascii-long.n.js','--offset',hex(offset),'--out',str(out)+'.trace.json'],check=True)
subprocess.run(['python3','bench/generic-loop/audit.py','--cache',str(cache),'--trace',str(out)+'.trace.json','--out',str(out)+'.path.txt'],check=True)
