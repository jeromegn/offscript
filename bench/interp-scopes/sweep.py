#!/usr/bin/env python3
"""Final sweep; caller supplies a foreground 8 GiB scope and outer timeout."""
import argparse,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',required=True);p.add_argument('--baseline',required=True);p.add_argument('--prefix',default='current');p.add_argument('--page-reps',type=int,default=500);a=p.parse_args()
root=Path('target/interp-scopes');files=(root/'workloads.txt').read_text().splitlines();page='/data/ferro-agents/shared-bench/page.js'
def measure(label,suffix,inputs,extra=()):
 subprocess.run(['python3','bench/interp-scopes/measure.py','--binary',a.binary,'--label',label,'--out',str(root/(suffix+'.jsonl'))]+list(extra)+inputs,check=True)
for label,setting,extra in [(a.prefix,'1',[]),(a.prefix+'-off','0',[]),('det-'+a.prefix,'1',['--modes','tiered','--env','FERROSCRIPT_TIER_DETERMINISTIC=1']),('det-'+a.prefix+'-off','0',['--modes','tiered','--env','FERROSCRIPT_TIER_DETERMINISTIC=1'])]:
 measure(label,label+'-workloads',files+([] if extra else [page]),['--slots',setting]+extra)
drivers=[str(f) for f in sorted((root/'drivers').glob('encode-*.js'))]
measure(a.prefix+'-encoder',a.prefix+'-encoder',drivers,['--reps','3'])
emission=[str(root/'drivers/encode-ascii-long.n.js'),str(root/'drivers/encode-ascii-long.0.js'),files[4],files[16],page]
subprocess.run(['python3','bench/interp-scopes/emission.py','--binary',a.binary,'--label',a.prefix+'-emission','--out',str(root/(a.prefix+'-emission.jsonl'))]+emission,check=True)
for setting in ['0','1']:
 measure(a.prefix+'-allocation-'+setting,a.prefix+'-allocation',files[::2]+[page],['--slots',setting,'--diagnostic'])
subprocess.run(['python3','bench/interp-scopes/page.py','--before',a.baseline,'--after',a.binary,'--before-label',a.prefix+'-base-page','--label',a.prefix,'--out',str(root/(a.prefix+'-page-repeats.jsonl')),'--reps','30','--modes','interp,tiered,native'],check=True)
subprocess.run(['python3','bench/interp-scopes/page.py','--before',a.binary,'--after',a.binary,'--before-label',a.prefix+'-off-page','--before-slots','0','--label',a.prefix,'--out',str(root/(a.prefix+'-page-ab.jsonl')),'--reps',str(a.page_reps)],check=True)
