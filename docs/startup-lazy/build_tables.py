#!/usr/bin/env python3
"""Render the production tables from compact reductions; no inferred timings."""
import argparse,json
from measure import ROOT
D=ROOT/'docs/startup-lazy'
p=argparse.ArgumentParser();p.add_argument('--native',action='store_true');a=p.parse_args()
mode='native' if a.native else 'tiered'
x=json.load(open(D/('built-native.json' if a.native else 'built-results.json')))['rows']
i=json.load(open(D/'built-identity-switch.json'))['rows']
shapes=json.load(open(D/'built-shapes.json'))
def pair(r,k,scale=1,digits=3):
 return ' → '.join(f"{r[k][v]['median']/scale:.{digits}f}" for v in ['control','candidate'])
def saving(r,k='time.wall_ms',scale=1,digits=3):
 v=r[k]['saved'];return f"{v['median']/scale:.{digits}f} [{v['ci95'][0]/scale:.{digits}f}, {v['ci95'][1]/scale:.{digits}f}]"
def line(cells):print('| '+' | '.join(str(c) for c in cells)+' |')
def header(cells):line(cells);line(['---']*len(cells))
print('Baseline: both CLI switches disabled. CPU columns are mean user/system time; wall and counters are medians. RSS is the median of sampled per-process peaks, a lower bound.\n')
header(['Program','Tiered descriptors' if not a.native else 'Restore specialization','Wall ms','User / system ms','Instructions U / K, M','Minor faults','Peak Anon / File, KiB'])
for name in ['empty','page','acorn','babel','terser']:
 r=x[name+'-'+mode+'/encoded']
 line([name,shapes[name]['functions'] if not a.native else 'not used',f"{r['time.wall_ms']['control']['median']:.3f}",
       f"{r['time.user_ms']['control']['mean']:.3f} / {r['time.sys_ms']['control']['mean']:.3f}",
       f"{r['perf.instructions:u']['control']['median']/1e6:.3f} / {r['perf.instructions:k']['control']['median']/1e6:.3f}",
       r['time.minor']['control']['median'],f"{r['rss.RssAnon']['control']['median']:.0f} / {r['rss.RssFile']['control']['median']:.0f}"])
print('\nPart 1, encoded restore with full teardown. Arrows are marginal medians; savings are paired control-minus-candidate medians with bootstrap 95% intervals. They need not equal subtraction of the marginal medians.\n')
header(['Program','Wall before → after, ms','Paired wall saved, ms [95%]','User instructions before → after, M','Minor faults before → after','Peak Anon before → after, KiB'])
for name in ['empty','page','acorn','babel','terser']:
 r=x[name+'-'+mode+'/encoded'];line([name,pair(r,'time.wall_ms'),saving(r),pair(r,'perf.instructions:u',1e6),pair(r,'time.minor',digits=0),pair(r,'rss.RssAnon',digits=0)])
print('\nPart 3, process-final CLI exit, with eager descriptors in both arms.\n')
header(['Program','Wall before → after, ms','Paired wall saved, ms [95%]','User instructions before → after, M','Minor faults before → after','Peak Anon before → after, KiB'])
for name in ['empty','page']:
 r=x[name+'-'+mode+'/exit'];line([name,pair(r,'time.wall_ms'),saving(r),pair(r,'perf.instructions:u',1e6),pair(r,'time.minor',digits=0),pair(r,'rss.RssAnon',digits=0)])
print('\nBoth CLI defaults together (encoded descriptors and process-final exit).\n')
header(['Program','Wall before → after, ms','Paired wall saved, ms [95%]','User instructions before → after, M','Minor faults before → after','Peak Anon before → after, KiB'])
for name in ['empty','page']:
 r=x[name+'-'+mode+'/combined'];line([name,pair(r,'time.wall_ms'),saving(r),pair(r,'perf.instructions:u',1e6),pair(r,'time.minor',digits=0),pair(r,'rss.RssAnon',digits=0)])
if not a.native:
 print('\nPart 2 uses the library example, with supplied identity in both arms: hint reuse disabled → enabled. Both arms fully release their Stores. These absolute times are not CLI controls.\n')
 header(['Program','Wall before → after, ms','Paired wall saved, ms [95%]','User instructions before → after, M','Minor faults before → after','Peak Anon before → after, KiB'])
 for name in ['empty','page']:
  r=i[name+'-supplied'];line([name,pair(r,'time.wall_ms'),saving(r),pair(r,'perf.instructions:u',1e6),pair(r,'time.minor',digits=0),pair(r,'rss.RssAnon',digits=0)])
print('\nHardware counter savings, kept separate from wall time. U/K are user/kernel instructions. Negative values mean extra work. These own-process PMU counts do not close the unresolved final-exit interval.\n')
header(['Experiment','Empty Δ instructions U / K, M','Page Δ instructions U / K, M','Page Δ kernel cycles, M'])
experiments=[('Encoded','encoded',x,'-'+mode+'/'),('CLI exit','exit',x,'-'+mode+'/'),('Both CLI defaults','combined',x,'-'+mode+'/')]
if not a.native:experiments.append(('Supplied identity, same API','supplied',i,'-'))
for label,variant,rows,suffix in experiments:
 def counts(name):
  r=rows[name+suffix+variant];return f"{r['perf.instructions:u']['saved']['median']/1e6:.3f} / {r['perf.instructions:k']['saved']['median']/1e6:.3f}"
 r=rows['page'+suffix+variant]
 line([label,counts('empty'),counts('page'),f"{r['perf.cycles:k']['saved']['median']/1e6:.3f}"])
