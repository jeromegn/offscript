#!/usr/bin/env python3
"""Generate URL UTS #46 metadata from Unicode 17 data, without implementation code.
Usage: generate_url_idna.py UCD_DIRECTORY OUTPUT
Inputs: IdnaMappingTable.txt, UnicodeData.txt, DerivedJoiningType.txt.
Record: start:u32, properties:u32, mapping-byte-offset:u32. Header: count:u32.
Properties: status:2, mark:1, CCC:8, joining:3, bidi:4, map-length:6.
All fields are little endian. Mapping payloads contain scalar u32s.
"""
import argparse,array,pathlib,struct,hashlib
p=argparse.ArgumentParser();p.add_argument('directory',type=pathlib.Path);p.add_argument('output',type=pathlib.Path);a=p.parse_args()
size=0x110000
props=array.array('I',[3|(11<<14)])*size
maps=array.array('I',[0])*size
payload=bytearray();intern={}
for raw in (a.directory/'IdnaMappingTable.txt').read_text().splitlines():
 line=raw.split('#')[0].strip()
 if not line:continue
 fields=[x.strip() for x in line.split(';')];span=fields[0].split('..');first,last=int(span[0],16),int(span[-1],16)
 status={'valid':0,'deviation':0,'ignored':1,'mapped':2,'disallowed':3}[fields[1]]
 mapping=tuple(int(x,16) for x in fields[2].split()) if status==2 else ()
 if mapping not in intern:
  intern[mapping]=len(payload);payload.extend(struct.pack('<'+'I'*len(mapping),*mapping))
 for cp in range(first,last+1):props[cp]=(props[cp]&~3)|status|(len(mapping)<<18);maps[cp]=intern[mapping]
bidis={x:i for i,x in enumerate(['L','R','AL','AN','EN','ES','CS','ET','ON','BN','NSM'])}
first=0
for line in (a.directory/'UnicodeData.txt').read_text().splitlines():
 f=line.split(';');cp=int(f[0],16)
 if f[1].endswith(', First>'):first=cp;continue
 start=first if f[1].endswith(', Last>') else cp
 value=(int(f[2].startswith('M'))<<2)|(int(f[3])<<3)|(bidis.get(f[4],11)<<14)
 mask=(1<<2)|(255<<3)|(15<<14)
 for c in range(start,cp+1):props[c]=(props[c]&~mask)|value
joining={'U':0,'R':1,'L':2,'D':3,'T':4,'C':5}
for raw in (a.directory/'DerivedJoiningType.txt').read_text().splitlines():
 line=raw.split('#')[0].strip()
 if not line:continue
 span,prop=[x.strip() for x in line.split(';')];ss=span.split('..');first,last=int(ss[0],16),int(ss[-1],16)
 for cp in range(first,last+1):props[cp]=(props[cp]&~(7<<11))|(joining[prop]<<11)
records=[];previous=None
for cp in range(size):
 value=(props[cp],maps[cp])
 if value!=previous:records.append((cp,*value));previous=value
base=4+len(records)*12
out=bytearray(struct.pack('<I',len(records)))
for cp,prop,offset in records:out.extend(struct.pack('<III',cp,prop,base+offset))
out.extend(payload);a.output.write_bytes(out)
print(len(records),'ranges;',len(payload),'mapping bytes;',len(out),'total bytes')
for f in ['IdnaMappingTable.txt','UnicodeData.txt','DerivedJoiningType.txt']:print(f,hashlib.sha256((a.directory/f).read_bytes()).hexdigest())
