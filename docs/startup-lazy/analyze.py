#!/usr/bin/env python3
"""Reduce receipts without pretending syscall wait time is kernel CPU time."""
import argparse,collections,json,pathlib,re,statistics,subprocess
from measure import ROOT

def receipt(path):
 x=json.loads(path.read_text());out={}
 for k,v in x['rows'].items():
  row={}
  for kind in ('time','perf','rss'):
   if not v[kind]:continue
   fields=v[kind][0]
   for field in fields:
    if isinstance(fields[field],(int,float)):
     vals=[r[field] for r in v[kind]];row[kind+'.'+field]={'median':statistics.median(vals),'min':min(vals),'max':max(vals),'mean':statistics.mean(vals)}
   if kind=='rss':
    for field in v[kind][0]['peak_kib']:
     vals=[r['peak_kib'][field] for r in v[kind]];row['rss.peak.'+field]={'median':statistics.median(vals),'min':min(vals),'max':max(vals)}
  out[k]=row
 return {'label':x['label'],'sha256':x['sha256'],'cpu':x['cpu'],'load_start':x['load_start'],'load_end':x.get('load_end'),'rows':out}

def syscalls(directory):
 out={}
 for path in directory.glob('*.strace-0.txt'):
  key=path.name.split('.strace-')[0];counts=collections.defaultdict(list);times=collections.defaultdict(list)
  for p in directory.glob(key+'.strace-*.txt'):
   for line in p.read_text().splitlines():
    b=line.split()
    if len(b)>=5 and b[0][0].isdigit() and b[-1]!='total':
     name=b[-1]
     try: times[name].append(float(b[1])*1000);counts[name].append(int(b[3]))
     except ValueError:pass
  out[key]={k:{'count_median':statistics.median(v),'strace_ms_median':statistics.median(times[k])} for k,v in counts.items()}
 return out

def phases(directory):
 out={}
 for p in directory.glob('*.phase-0.txt'):
  key=p.name.split('.phase-')[0];values=collections.defaultdict(list);meta=[]
  for path in directory.glob(key+'.phase-*.txt'):
   current=collections.defaultdict(lambda:[0.0]*6)
   for line in path.read_text().splitlines():
    if line.startswith('sprobe,'):
     b=line.split(',');name=b[1]
     for i,v in enumerate(b[2:8]):current[name][i]+=float(v)
    elif line.startswith('smeta,') and path==p: meta.append(dict((k,int(v)) for k,v in (pair.split('=') for pair in line.split(',')[1:])))
    elif line.startswith('ferroscript-load '):
     m=re.match(r'ferroscript-load (.*?)\s+([\d.]+) ms total\s+([\d.]+) ms user\s+([\d.]+) ms sys\s+([\d.]+) ms minor faults (\d+)',line)
     if m:
      name,wall,total,user,sys,fault=m.groups();current['load '+name]=[0,0,float(user)*1000,float(sys)*1000,float(fault),float(wall)*1e6]
   for name,row in current.items(): values[name].append(row)
  out[key]={'metadata':meta,'phases':{name:dict(zip(['instructions','cycles','user_us','sys_us','minor','wall_ns'],[statistics.median(r[i] for r in rows) for i in range(6)])) for name,rows in values.items()}}
 return out

def profiles(directory,key,event):
 leaf=collections.Counter();total=0;lost=0;throttle=0
 for p in directory.glob(key+'.'+event+'.data.*'):
  result=subprocess.run(['perf','script','-G','-i',str(p),'-F','comm,pid,tid,time,event,ip,sym,dso'],capture_output=True,text=True,check=True)
  for line in result.stdout.splitlines():
   m=re.match(r'\s*(\S+)\s+(\d+)/(\d+)\s+([\d.]+):\s+\S+:\s+[0-9a-f]+ (.*) \((.*)\)$',line)
   if m:leaf[m[5]]+=1;total+=1
  raw=subprocess.run(['perf','script','-D','-i',str(p)],capture_output=True,text=True,check=True).stdout
  throttle+=raw.count('PERF_RECORD_THROTTLE');lost+=raw.count('PERF_RECORD_LOST')
 return {'samples':total,'lost_records':lost,'throttle_records':throttle,'symbols':leaf.most_common(80)}

if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('directory');p.add_argument('--kind',choices=['receipt','syscalls','phases','profiles'],default='receipt');a=p.parse_args();d=pathlib.Path(a.directory)
 if a.kind=='receipt':r=receipt(d/'receipt.json')
 elif a.kind=='syscalls':r=syscalls(d)
 elif a.kind=='phases':r=phases(d)
 else:r={key:{event:profiles(d,key,event) for event in ['instructions','cycles']} for key in sorted({p.name.split('.')[0] for p in d.glob('*.instructions.data.0')})}
 print(json.dumps(r,indent=2))
