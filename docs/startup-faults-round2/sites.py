#!/usr/bin/env python3
"""Counterfactual: site-arena pages touched with/without the fresh-zero fill.
Virtual pages are exact within complete runs; events can repeat a page.
"""
import pathlib,re,json,statistics
from measure import ROOT
T=ROOT/'target/startup-faults-round2';out={};start,end=2328496,5972496
for kind in (['joint-primed-old','joint-primed-on']if(T/'joint-primed-on').exists()else['joint-clean','joint-on']):
 rows=[]
 for path in sorted((T/kind).glob('page-native.*.quality.json')):
  q=json.loads(path.read_text())
  if q['lost']or q['throttled']:continue
  stem=str(path).removesuffix('.quality.json');err=pathlib.Path(stem+'.stderr').read_text()
  m=re.search(r'runtime linear range: (0x[0-9a-f]+)',err)
  if not m:continue
  base=int(m[1],16);events=0;pages=set()
  for line in pathlib.Path(stem+'.txt').read_text().splitlines():
   m=re.match(r'\s*\S+\s+\d+(?:/\d+)?\s+[\d.]+:\s+page-faults[^:]*:\s+([0-9a-f]+)',line)
   if m:
    at=int(m[1],16)-base
    if start<=at<end:events+=1;pages.add(at//4096)
  rows.append({'events':events,'pages':len(pages)})
 out[kind]={'runs':len(rows),'site_range':[start,end],'range_pages':(end+4095)//4096-start//4096,'events':statistics.median(r['events']for r in rows),'unique_pages':statistics.median(r['pages']for r in rows),'min_pages':min(r['pages']for r in rows),'max_pages':max(r['pages']for r in rows)}
(ROOT/'docs/startup-faults-round2/site-pages.json').write_text(json.dumps(out,indent=2)+'\n');print(json.dumps(out,indent=2))
