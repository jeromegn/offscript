#!/usr/bin/env python3
"""Exact body sizes from a load's actual serialized ELF and matching unit Wasm.
Only defined Wasm functions are source bodies; trampolines and alignment remain
in text_bytes, not in body-byte totals. No native recompilation is performed.
"""
import argparse
import json
import re
import struct
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--native',type=Path,required=True)
p.add_argument('--wasm',type=Path,help='matching Wasm, when available')
p.add_argument('--output',type=Path,required=True)
a=p.parse_args()
b=a.native.read_bytes()
assert b[:6]==b'\x7fELF\x02\x01', 'requires ELF64 little endian'
off=struct.unpack_from('<Q',b,40)[0]; size,n,index=struct.unpack_from('<HHH',b,58)
sections=[struct.unpack_from('<IIQQQQIIQQ',b,off+i*size) for i in range(n)]
s=sections[index]; names=b[s[4]:s[4]+s[5]]
def string(data,at): return data[at:data.index(b'\0',at)].decode()
rows=[]; text_bytes=0
for section in sections:
    if string(names,section[0])=='.text': text_bytes=section[5]
    if section[1]!=2: continue
    strings=sections[section[6]]; strings=b[strings[4]:strings[4]+strings[5]]
    for at in range(section[4],section[4]+section[5],section[9]):
        name,info,other,ndx,value,length=struct.unpack_from('<IBBHQQ',b,at)
        if info & 15 != 2 or not length: continue
        match=re.fullmatch(r'wasm\[\d+\]::function\[(\d+)\](?:::(.*))?',string(strings,name))
        if match: rows.append(dict(index=int(match[1]),name=match[2],native_bytes=length))
sizes=[]
if a.wasm:
    w=a.wasm.read_bytes(); assert w[:8]==b'\0asm\x01\0\0\0'
    def leb(at):
        value=shift=0
        while True:
            byte=w[at];at+=1;value|=(byte&127)<<shift
            if byte<128:return value,at
            shift+=7
    sizes=[]; at=8
    while at<len(w):
        kind=w[at];length,start=leb(at+1);at=start+length
        if kind!=10:continue
        count,pos=leb(start)
        for _ in range(count):
            length,pos=leb(pos);sizes.append(length);pos+=length
        assert pos==at
    rows.sort(key=lambda r:r['index']);assert len(rows)==len(sizes),(len(rows),len(sizes))
    base=rows[0]['index'] if rows else 0
    for i,(row,length) in enumerate(zip(rows,sizes)):
        assert row['index']==base+i
        row['wasm_bytes']=length
result=dict(text_bytes=text_bytes,serialized_bytes=len(b),rows=rows)
a.output.write_text(json.dumps(result)+'\n')
print(json.dumps(dict(functions=len(rows),text_bytes=text_bytes,serialized_bytes=len(b),native_body_bytes=sum(r['native_bytes'] for r in rows),wasm_code_bytes=sum(sizes) if a.wasm else None)))
