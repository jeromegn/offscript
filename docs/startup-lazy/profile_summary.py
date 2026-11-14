#!/usr/bin/env python3
"""Keep per-program phase leaves small; full strings/stacks remain in target."""
import json,pathlib
from measure import ROOT
out=ROOT/'docs/startup-lazy';base=ROOT/'target/startup-lazy';limits={}
for mode in ['elf','map']:
 x=json.load(open(base/f'phase-{mode}-mono/summary.json'));low=json.load(open(base/f'phase-{mode}-nativepage-low/summary.json'))
 x['page-native']['cycles:u']=low['page-native']['cycles:u'];limits[mode]={}
 for key,r in x.items():
  limits[mode][key]={}
  for event,v in r.items():
   v.setdefault('period',8000009 if event=='instructions:u' else 2000003)
   limits[mode][key][event]={k:v[k] for k in ['period','samples','throttle_records','lost_records','included_runs','excluded_throttled_runs']}
   for p in v['phases'].values():
    p['top_leaves']=[[s if len(s)<520 else s[:290]+' … '+s[-220:],n] for s,n in p['top_leaves'][:3]]
  p=out/f'phase-{mode}-{key}.json';p.write_text(json.dumps(r,indent=1)+'\n');assert p.stat().st_size<102400,p
(out/'profile-limits.json').write_text(json.dumps(limits,indent=1)+'\n')
print('saved per-phase leaves; unthrottled included runs minimum',min(v['included_runs'] for r in limits.values() for s in r.values() for v in s.values()))
