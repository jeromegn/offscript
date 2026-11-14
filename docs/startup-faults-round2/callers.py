#!/usr/bin/env python3
"""Untimed user call stacks for mapping/thread syscalls; logs stay in target."""
import os,subprocess,pathlib,argparse,json
from measure import ROOT,P
parser=argparse.ArgumentParser();parser.add_argument('--stacks',action='store_true');args=parser.parse_args()
os.sched_setaffinity(0,{15});base=ROOT/'target/startup-faults-round2';out=base/'callers';out.mkdir(exist_ok=True)
for case,source in P.items():
 env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(base/'cache/final5'/case)}
 cmd=[str(base/'bin/final5/baseline'),'run',*(['--tiered']if case.endswith('tiered')else[]),str(source)]
 subprocess.run(['strace',*(['-k']if args.stacks else[]),'-f','-yy','-T','-e','trace=mmap,munmap,mprotect,madvise,clone3','-o',str(out/(case+'.strace')),'--',*cmd],env=env,preexec_fn=lambda:os.sched_setaffinity(0,{3}),stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True)
 print(case,flush=True)
