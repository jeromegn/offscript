#!/usr/bin/env python3
"""Compact receipts, paired median wall savings, mean CPU-time savings and CIs."""
import json,statistics as S,random,pathlib,sys,math,os
os.sched_setaffinity(0,{14})
from measure import ROOT
label=sys.argv[1];x=json.load(open(ROOT/'target/startup-faults-round2'/label/'receipt.json'));out={'binary_sha256':x['binary_sha256'],'cpu':x['cpu'],'label':label,'rows':{},'contrasts':{},'windows':x['windows']}
def ci(values,mean=False):
 rng=random.Random(401);stat=S.mean if mean else S.median;n=len(values)
 samples=sorted(stat(rng.choices(values,k=n))for _ in range(6000))
 return [samples[150],samples[5849]]
for key,r in x['rows'].items():
 row={}
 for kind,fields in [('time',['wall_ms','user_ms','sys_ms','minor','major']),('perf',['instructions:u','instructions:k','cycles:u','cycles:k','minor-faults','major-faults'])]:
  if not r[kind]:continue
  row[kind]={'n':len(r[kind]),**{field:{'median':S.median(v[field]for v in r[kind]),'mean':S.mean(v[field]for v in r[kind])}for field in fields}}
 if r['rss']:row['rss']={'n':len(r['rss']),**{f:S.median(v['peak_kib'][f]for v in r['rss'])for f in ['RssAnon','RssFile','VmRSS']},'max_sampler_gap_ms':max(v['max_sample_gap_ms']for v in r['rss'])}
 out['rows'][key]=row
cases=sorted(set(k.split('/')[0]for k in x['rows']));variants=set(k.split('/')[1]for k in x['rows'])
contrasts=[('old','fresh'),('fresh','mapped'),('mapped','all'),('all','populate'),('old','all')]
if 'old1'in variants:contrasts=[(a+n,b+n)for n in ['1','2']for a,b in contrasts]
for c in cases:
 for a,b in contrasts:
  if c+'/'+a not in x['rows']or c+'/'+b not in x['rows']:continue
  left,right=x['rows'][c+'/'+a],x['rows'][c+'/'+b];result={}
  for field in ['wall_ms','user_ms','sys_ms','minor']:
   if not left['time']or not right['time']:continue
   vals=[p[field]-q[field]for p,q in zip(left['time'],right['time'])];mean=field in ['user_ms','sys_ms']
   result[field]={'saving':(S.mean if mean else S.median)(vals),'ci95':ci(vals,mean)}
  for field in ['instructions:u','instructions:k','cycles:u','cycles:k','minor-faults']:
   if left['perf']and right['perf']:result[field]={'saving':S.median(p[field]-q[field]for p,q in zip(left['perf'],right['perf']))}
  if left['rss']and right['rss']:
   for field in ['RssAnon','RssFile','VmRSS']:result[field]={'saving_kib':S.median(p['peak_kib'][field]-q['peak_kib'][field]for p,q in zip(left['rss'],right['rss']))}
  out['contrasts'][c+'/'+a+'-'+b]=result
if 'old1' in variants:
 out['store_increments']={};out['incremental_contrasts']={}
 for c in cases:
  increments={}
  for v in ['old','fresh','mapped','all','populate']:
   if c+'/'+v+'1'not in x['rows']:continue
   a=x['rows'][c+'/'+v+'1'];b=x['rows'][c+'/'+v+'2'];inc={}
   for field in ['wall_ms','sys_ms','minor']:
    values=[q[field]-p[field]for p,q in zip(a['time'],b['time'])];inc[field]=values
   for field in ['instructions:u','instructions:k','cycles:k']:
    inc[field]=[q[field]-p[field]for p,q in zip(a['perf'],b['perf'])]
   for field in ['RssAnon','RssFile','VmRSS']:
    inc[field]=[q['peak_kib'][field]-p['peak_kib'][field]for p,q in zip(a['rss'],b['rss'])]
   increments[v]=inc
   out['store_increments'][c+'/'+v]={field:{'increment':(S.mean if field=='sys_ms'else S.median)(values),'ci95':ci(values,field=='sys_ms')}for field,values in inc.items()}
  for a,b in [('old','fresh'),('fresh','mapped'),('mapped','all'),('all','populate'),('old','all')]:
   if a not in increments or b not in increments:continue
   out['incremental_contrasts'][c+'/'+a+'-'+b]={}
   for field in increments[a]:
    values=[p-q for p,q in zip(increments[a][field],increments[b][field])]
    out['incremental_contrasts'][c+'/'+a+'-'+b][field]={'saving':(S.mean if field=='sys_ms'else S.median)(values),'ci95':ci(values,field=='sys_ms')}
path=ROOT/'docs/startup-faults-round2'/(label+'-results.json');path.write_text(json.dumps(out,indent=1)+'\n')
for key,r in out['contrasts'].items():
 if 'wall_ms'in r:print(key,'wall',r['wall_ms'],'sys',r['sys_ms'],'faults',r['minor']['saving'],'anon',r.get('RssAnon'),'file',r.get('RssFile'))
# Small raw time/RSS vectors, split per program to respect the 100 KiB cap.
for c in cases:
 raw={'binary_sha256':x['binary_sha256'],'cpu':3,'label':label,'case':c,'rows':{}}
 for key,r in x['rows'].items():
  if key.split('/')[0]!=c:continue
  raw['rows'][key.split('/')[1]]={'env':r['env'],'wall_ms':[v['wall_ms']for v in r['time']],'sys_ms':[v['sys_ms']for v in r['time']],'minor':[v['minor']for v in r['time']],'RssAnon':[v['peak_kib']['RssAnon']for v in r['rss']],'RssFile':[v['peak_kib']['RssFile']for v in r['rss']]}
 (path.parent/(label+'-'+c+'.json')).write_text(json.dumps(raw,separators=(',',':'))+'\n')
