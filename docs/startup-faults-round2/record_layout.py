#!/usr/bin/env python3
"""Read only the unchanged postcard name/descriptor directory, no executable data."""
import json,pathlib,sys
root=pathlib.Path(__file__).resolve().parents[2]
cache=pathlib.Path(sys.argv[1])if len(sys.argv)>1 else root/'target/startup-faults-round2/cache/final/page-tiered/runtimes'
rows=[]
for path in cache.glob('*.lazy-link'):
 b=path.read_bytes();p=16
 if b[:8] not in (b'fslazy2\0',b'fslazy4\0',b'fslazy5\0'):continue
 header=int.from_bytes(b[8:16],'little')
 def integer():
  global p
  n=shift=0
  while True:
   v=b[p];p+=1;n|=(v&127)<<shift
   if v<128:return n
   shift+=7
 def names():
  global p
  count=integer();size=0;start=p
  for _ in range(count):
   integer();n=integer();size+=n;p+=n
  return count,size,start,p
 n,size,start,end=names();integer();integer();p+=32;deps,dep_bytes,_,_=names();p+=1
 descriptor=integer()
 rows.append({'record':path.name,'record_bytes':len(b),'header_bytes':header+16,'name_count':n,'name_payload_bytes':size,'owned_name_min_bytes':32*n+size,'mapped_index_bytes':12*n,'mapped_name_page_span':((end+4095)//4096-start//4096)*4096,'name_directory_at':[start,end],'descriptor_bytes':descriptor,'dependencies':deps,'dependency_payload_bytes':dep_bytes})
print(json.dumps(rows,indent=2))
