#!/usr/bin/env python3
"""ELF section sizes (actual mapped image bytes, not host CLI size)."""
import json,pathlib,struct,sys

def sections(path):
 b=path.read_bytes();assert b[:6]==b'\x7fELF\x02\x01'
 off=struct.unpack_from('<Q',b,40)[0];size,n,names=struct.unpack_from('<HHH',b,58)
 fields=[struct.unpack_from('<IIQQQQIIQQ',b,off+i*size) for i in range(n)]
 strings=b[fields[names][4]:fields[names][4]+fields[names][5]]
 result={}
 for f in fields:
  name=strings[f[0]:].split(b'\0',1)[0].decode()
  if name:result[name]={'offset':f[4],'bytes':f[5]}
 return result

if __name__=='__main__':
 root=pathlib.Path(sys.argv[1]);out={}
 for d in sorted(root.iterdir()):
  directory=d/'empty-tiered/runtimes'
  if not directory.is_dir():continue
  images=[p for p in directory.glob('runtime-v*.cwasm') if p.stat().st_size>1_000_000]
  if not images:continue
  p=max(images,key=lambda p:p.stat().st_size);sec=sections(p)
  wasm=list(directory.glob('runtime-v*.wasm'))
  out[d.name]={'image_bytes':p.stat().st_size,'wasm_bytes':max(p.stat().st_size for p in wasm) if wasm else None,'sections':sec}
 print(json.dumps(out,indent=2))
