#!/usr/bin/env python3
"""Paired medians and bootstrap confidence intervals, controls adjacent in time.
Uncertainty is across complete processes, not sampled instructions.
"""
import collections,json,pathlib,random,statistics,sys

def stats(v):return {'median':statistics.median(v),'min':min(v),'max':max(v),'mean':statistics.mean(v),'mad':statistics.median(abs(x-statistics.median(v)) for x in v)}
def ci(values):
 r=random.Random(117);draws=sorted(statistics.median(r.choices(values,k=len(values))) for _ in range(2000));return [draws[49],draws[1949]]
x=json.load(open(sys.argv[1]));rows=x['rows'];out={'binary_sha256':x.get('binary_sha256'),'cpu':x['cpu'],'loads':x.get('loads'),'quiet_checks':x.get('quiet_checks'),'rows':{}}
for key,row in rows.items():
 program,variant=key.split('/');c=rows[program+'/control'];summary={'variant':variant,'program':program,'control':{},'measured':{},'saving':{}}
 for kind in ['time','perf','rss']:
  if not row[kind] or not c[kind]:continue
  for field in (['instructions:u','cycles:u','minor-faults:u','major-faults:u'] if kind=='perf' else ['wall_ms','user_ms','sys_ms','minor','major','maxrss_kib']):
   if field not in row[kind][0]:continue
   k=kind+'.'+field;vals=[v[field] for v in row[kind]];ctrl=[v[field] for v in c[kind]];delta=[a-b for a,b in zip(ctrl,vals)]
   summary['measured'][k]=stats(vals);summary['control'][k]=stats(ctrl);summary['saving'][k]={**stats(delta),'ci95_median':ci(delta)}
  if kind=='rss':
   for field in row[kind][0]['peak_kib']:
    k='rss.peak.'+field;vals=[r['peak_kib'][field] for r in row[kind]];ctrl=[r['peak_kib'][field] for r in c[kind]];delta=[a-b for a,b in zip(ctrl,vals)]
    summary['measured'][k]=stats(vals);summary['control'][k]=stats(ctrl);summary['saving'][k]={**stats(delta),'ci95_median':ci(delta)}
 out['rows'][key]=summary
print(json.dumps(out,indent=2))
