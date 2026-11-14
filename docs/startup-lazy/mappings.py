#!/usr/bin/env python3
"""Summarize phase smaps by backing, without adding RSS to page-cache usage."""
import collections,json,pathlib,re,sys

def parse(path):
 rows=[];row=None
 for line in path.read_text().splitlines():
  m=re.match(r'([0-9a-f]+)-([0-9a-f]+) (\S+) ([0-9a-f]+) \S+ \S+\s*(.*)',line)
  if m:
   row={'start':int(m[1],16),'end':int(m[2],16),'perms':m[3],'offset':int(m[4],16),'path':m[5]};rows.append(row)
  elif row:
   m=re.match(r'(\w+):\s+(\d+) kB',line)
   if m:row[m[1]]=int(m[2])
 return rows

def group(row):
 p=row['path']
 if '.lazy-link' in p:return 'placed script data'
 if '.cwasm' in p:return 'native code+metadata artifact'
 if p.endswith('/baseline') or p.endswith('/experiment') or p.endswith('/experiment-final'):return 'CLI image'
 if '/nix/store/' in p:return 'shared libraries'
 if p=='[stack]':return 'main stack'
 return 'anonymous+other'

out={}
for directory in pathlib.Path(sys.argv[1]).glob('*.smaps'):
 key=directory.name.removesuffix('.smaps');out[key]={}
 for path in sorted(directory.glob('*.smaps')):
  name=path.with_suffix('.phase').read_text();values=collections.defaultdict(collections.Counter)
  for row in parse(path):
   g=values[group(row)];g['virtual_kib']+=(row['end']-row['start'])//1024;g['mappings']+=1
   for k in ['Rss','Anonymous','Private_Dirty','Shared_Clean','Private_Clean','Pss','Swap']:g[k]+=row.get(k,0)
  out[key][name]={k:dict(v) for k,v in values.items()}
print(json.dumps(out,indent=2))
