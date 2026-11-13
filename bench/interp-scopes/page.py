#!/usr/bin/env python3
"""Alternate warm before/after page visits; each measurement discards a warm-up."""
import argparse,subprocess
p=argparse.ArgumentParser();p.add_argument('--before-label',default='base-page');p.add_argument('--before-slots',choices=['0','1']);p.add_argument('--before',required=True);p.add_argument('--after',required=True);p.add_argument('--label',required=True);p.add_argument('--out',required=True);p.add_argument('--reps',type=int,default=20);p.add_argument('--modes',default='tiered');a=p.parse_args()
for mode in a.modes.split(','):
 for rep in range(a.reps):
  for label,binary in [(a.before_label,a.before),(a.label+'-page',a.after)]:
   setting=['--slots',a.before_slots] if label==a.before_label and a.before_slots else []
   subprocess.run(['python3','bench/interp-scopes/measure.py','--binary',binary,'--label',label,'--out',a.out,'--cpu','28','--poll-ms','0.5','--modes',mode]+setting+['/data/ferro-agents/shared-bench/page.js'],check=True)
