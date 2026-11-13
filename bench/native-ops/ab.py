#!/usr/bin/env python3
"""Sequential same-binary A/B phases, with private caches for each mask."""
import argparse,os,subprocess
p=argparse.ArgumentParser();p.add_argument('--binary',required=True);p.add_argument('--cpu',default='27');p.add_argument('--out',required=True);p.add_argument('--reps',default='2');p.add_argument('files',nargs='+');a=p.parse_args()
for mask in [0,1,3,7]:
 env=dict(os.environ)
 for bit,name in enumerate(['LENGTH','STRING','STORE']):env['FERROSCRIPT_NATIVE_'+name]='1' if mask & (1<<bit) else '0'
 args=['python3','bench/native-ops/measure.py','--cpu',a.cpu,'--binary',a.binary,'--label','nativeops-ab'+str(mask),'--out',a.out,'--modes','native,tiered','--reps',a.reps]+a.files
 subprocess.run(args,env=env,check=True)
