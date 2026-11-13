#!/usr/bin/env python3
"""Resolve a ptrace path against cached ELF symbols and verify executed bytes."""
import argparse,collections,json,re,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--cache',type=Path,required=True);p.add_argument('--trace',type=Path,required=True);p.add_argument('--out',type=Path,required=True);a=p.parse_args()
rows=json.loads(a.trace.read_text());needed={r['symbol'] for r in rows};instructions=collections.defaultdict(list)
for elf in a.cache.rglob('*.cwasm'):
 symbols=subprocess.check_output(['objdump','-t',str(elf)],text=True)
 if not any(name in symbols for name in needed):continue
 text=subprocess.check_output(['objdump','-d','--insn-width=16',str(elf)],text=True);name='';base=0
 for line in text.splitlines():
  header=re.match(r'^([0-9a-f]+) <(.+)>:',line)
  if header:
   base=int(header[1],16);name=re.sub(r'^wasm\[\d+\]::function\[\d+\]::','',header[2]);continue
  if name not in needed:continue
  inst=re.match(r'\s*([0-9a-f]+):\s*((?:[0-9a-f]{2} )+)\s*([^\s].*)',line)
  if inst:instructions[name,int(inst[1],16)-base].append((inst[2].strip().replace(' ',''),inst[3]))
lines=[]
for i,row in enumerate(rows,1):
 key=row['symbol'],int(row['offset'],16)
 matches=[(code,text) for code,text in instructions[key] if row['bytes'].startswith(code)]
 if not matches:raise RuntimeError(f'ELF bytes do not match instruction {i}: {key}')
 lines.append(f'{i:3} {row["symbol"]:84} +{row["offset"]:6} {matches[0][1]}')
a.out.write_text('\n'.join(lines)+'\n')
print('Verified',len(rows),'executed instructions against cached ELF bytes')
for symbol,count in collections.Counter(r['symbol'] for r in rows).most_common():print(count,symbol)
