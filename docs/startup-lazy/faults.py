#!/usr/bin/env python3
"""Join every user-fault address to its latest MMAP2; report origins separately.
Kernel-origin faults during read()/exec are absent from page-faults:u.
"""
import collections,json,pathlib,re,subprocess,sys,statistics
from measure import ROOT

def one(path):
 lines=subprocess.run(['perf','script','-i',str(path),'--show-mmap-events','--ns','-F','comm,pid,tid,time,event,ip,sym,dso,addr'],capture_output=True,text=True,check=True).stdout.splitlines()
 maps=[];samples=[];current=None
 for line in lines:
  m=re.search(r'PERF_RECORD_MMAP2 (\d+)/(\d+): \[(0x[0-9a-f]+)\((0x[0-9a-f]+)\).*\]: ([-rwxps]+) (.*)',line)
  if m:maps.append((int(m[3],16),int(m[3],16)+int(m[4],16),m[5],m[6]));continue
  m=re.match(r'\s*(\S+)\s+(\d+)/(\d+)\s+([\d.]+): page-faults:u:\s+([0-9a-f]+) (.*)',line)
  if m:
   addr=int(m[5],16);region=next((v for v in reversed(maps) if v[0]<=addr<v[1]),(0,0,'?','unknown'))
   current={'comm':m[1],'address':addr,'region':region,'stack':[]};samples.append(current)
  elif line.startswith('\t') and current:
   m=re.match(r'\s+[0-9a-f]+ (.*) \((.*)\)$',line)
   if m:current['stack'].append(m[1])
 regions=collections.Counter();origins=collections.Counter();joint=collections.Counter();stacks=collections.Counter()
 for sample in samples:
  lo,hi,perms,name=sample['region'];stack=';'.join(sample['stack']);leaf=sample['stack'][0] if sample['stack'] else '?'
  if '.lazy-link' in name:region='placed data (private file)'
  elif '.cwasm' in name:region='native artifact (file)'
  elif name.endswith('/baseline') or name.endswith('/experiment'):region='CLI image'
  elif '/nix/store' in name:region='shared library/loader'
  elif '[stack]' in name:region='main stack'
  else:region='anonymous/other'
  if 'ld-linux' in stack or '_dl_' in stack:origin='ELF loader/relocations'
  elif 'TypeRegistry' in stack or 'register_module_types' in stack:origin='type registry'
  elif 'postcard' in stack or 'serde' in stack or 'lazy::decode' in stack:origin='metadata/descriptor decode'
  elif 'link_independent_script' in stack or 'register_hashed_names' in stack:origin='script link/names'
  elif 'instantiate' in stack or 'initialize_vmctx' in stack:origin='instance/VMContext'
  elif 'sha2' in stack or 'sha256' in stack:origin='hashing'
  elif 'fs_tier0' in stack or 'wasm[' in stack:origin='guest/GC/bytecode'
  elif 'rjem' in stack or 'alloc' in stack or 'memmove' in stack or 'memset' in stack:origin='allocator/copy (caller unresolved)'
  else:origin='other host/runtime'
  regions[region]+=1;origins[origin]+=1;joint[(region,origin)]+=1;stacks[leaf]+=1
 return {'total_user_faults':len(samples),'regions':dict(regions),'origins':dict(origins),'joint':[[*k,v] for k,v in joint.most_common()], 'leaf_symbols':stacks.most_common(35)}
if __name__=='__main__':
 d=pathlib.Path(sys.argv[1]);out={}
 for key in ['empty-tiered','page-tiered']:
  rows=[one(p) for p in sorted(d.glob(key+'.page-faults.data.*')) if p.suffix[1:].isdigit()]
  out[key]={'runs':len(rows),'total_user_faults_median':statistics.median(r['total_user_faults'] for r in rows),'regions_median':{k:statistics.median(r['regions'].get(k,0) for r in rows) for k in set().union(*(r['regions'] for r in rows))},'origins_median':{k:statistics.median(r['origins'].get(k,0) for r in rows) for k in set().union(*(r['origins'] for r in rows))},'example':rows[0]}
 print(json.dumps(out,indent=2))
