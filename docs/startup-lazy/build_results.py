#!/usr/bin/env python3
"""Compact paired reductions, preserving hardware kernel counters separately."""
import hashlib,json,pathlib,random,statistics
from measure import ROOT
D=ROOT/'docs/startup-lazy';T=ROOT/'target/startup-build'
def summary(values):
 r=random.Random(997);draws=sorted(statistics.median(r.choices(values,k=len(values))) for _ in range(2000))
 return {'median':statistics.median(values),'mean':statistics.mean(values),'ci95':[draws[49],draws[1949]]}
for label,filename,sep,base_variant,selected in [('final3','built-results.json','/','control',None),('final3-native','built-native.json','/','control',None),('identity3','built-identity.json','-','control',None),('identity3','built-identity-switch.json','-','disabled',{'supplied'})]:
 x=json.load(open(T/label/'receipt.json'));out={k:x[k] for k in ['binary_sha256','cpu','loads']};out['cohort']=label;out['baseline_variant']=base_variant;out['rows']={}
 for key,r in x['rows'].items():
  if key.endswith(sep+base_variant) or (selected and key.rsplit(sep,1)[-1] not in selected):continue
  base=key.rsplit(sep,1)[0];c=x['rows'][base+sep+base_variant];v={}
  for kind,fields in [('time',['wall_ms','user_ms','sys_ms','minor','major']),('perf',['instructions:u','instructions:k','cycles:u','cycles:k','minor-faults','major-faults'])]:
   for f in fields:
    if not r[kind] or not isinstance(r[kind][0].get(f),(int,float)):continue
    a=[q[f] for q in c[kind]];b=[q[f] for q in r[kind]];v[kind+'.'+f]={'control':summary(a),'candidate':summary(b),'saved':summary([a-b for a,b in zip(a,b)])}
  for f in ['RssAnon','RssFile','VmRSS']:
   a=[q['peak_kib'][f] for q in c['rss']];b=[q['peak_kib'][f] for q in r['rss']];v['rss.'+f]={'control':summary(a),'candidate':summary(b),'saved':summary([a-b for a,b in zip(a,b)])}
  out['rows'][key]=v
 w=x.get('timed_windows',[]);good=[v for v in w if v['accepted']];out['quiet']={'accepted':len(good),'rejected':len(w)-len(good),'busy_range':[min(s['host_busy_percent'] for s in good),max(s['host_busy_percent'] for s in good)],'load_1m_range':[min(s['load'][0] for s in w),max(s['load'][0] for s in w)]}
 p=D/filename;p.write_text(json.dumps(out,indent=1)+'\n');assert p.stat().st_size<=102400,(p,p.stat().st_size)
print('reduced')
