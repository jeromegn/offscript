#!/usr/bin/env python3
"""Exact guest-only instruction windows for the opt-in interpreter probe.
Preparation, startup, warmup and output verification are outside perf's window.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import sys

ROOT = Path(__file__).resolve().parents[2]

def count(command, env, cpu, repetitions=3):
    samples = []
    for _ in range(repetitions):
        with tempfile.TemporaryDirectory(prefix='tier0-perf-') as tmp:
            tmp = Path(tmp)
            ctl, ack, output = [tmp / x for x in ('ctl','ack','perf')]
            os.mkfifo(ctl); os.mkfifo(ack)
            runenv = dict(env, PROBE_PERF_CTL=str(ctl), PROBE_PERF_ACK=str(ack))
            result = subprocess.run(['perf','stat','-D','-1','--control',f'fifo:{ctl},{ack}',
                '-x,','-o',str(output),'-e','instructions:u','--','taskset','-c',cpu,*map(str,command)],
                env=runenv,capture_output=True,text=True)
            if result.returncode:
                raise RuntimeError(f'{command}\n{result.stdout}\n{result.stderr}\n{output.read_text()}')
            line = next(l for l in output.read_text().splitlines() if 'instructions:u' in l)
            samples.append(int(line.split(',')[0]))
    return samples

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--probe',type=Path,required=True)
    p.add_argument('--work',type=Path,default=ROOT/'target/tier0')
    p.add_argument('--cpu',default='12')
    p.add_argument('--iterations',type=int,default=1_000_000)
    p.add_argument('--repetitions',type=int,default=3)
    p.add_argument('--registers',nargs='+',default=['array','table','locals'])
    p.add_argument('--dispatch',nargs='+',default=['loop','tail'])
    p.add_argument('--cases',nargs='+',default=['empty','nop','register','read_own','write_own','call_direct','call_method','add_boxed','frame_empty','frame'])
    a=p.parse_args(); a.probe=a.probe.resolve();a.work=a.work.resolve();a.work.mkdir(parents=True,exist_ok=True)
    subprocess.run([a.probe,'source',ROOT/'bench/tier0/skeleton.js',a.work/'skeleton.wat'],check=True)
    results={}; env=dict(os.environ)
    for dispatch in a.dispatch:
        for registers in a.registers:
            rows={}
            for case in a.cases:
                prefix=a.work/f'{dispatch}-{registers}-{case}'
                subprocess.run([sys.executable,ROOT/'bench/tier0/dispatch.py',a.work/'skeleton.wat',prefix.with_suffix('.wat'),
                    '--dispatch',dispatch,'--registers',registers,'--case',case],check=True)
                prepared=subprocess.run([a.probe,'prepare',prefix.with_suffix('.wat'),prefix.with_suffix('.cwasm')],env=env,capture_output=True,text=True)
                if prepared.returncode: raise RuntimeError(prepared.stderr)
                expected = 1 if case=='read_own' else 1001.5 if case=='add_boxed' else 0
                counts=[]
                for n in (a.iterations,0):
                    counts.append(count([a.probe,'run',prefix.with_suffix('.cwasm'),n,expected if n else 0],env,a.cpu,a.repetitions))
                per=(min(counts[0])-min(counts[1]))/a.iterations
                rows[case]={'raw':counts,'per_iteration':per,'artifact':prepared.stdout.strip()}
                print(dispatch,registers,case,per,flush=True)
            empty=rows['empty']['per_iteration']
            for case,row in rows.items():
                row['net']=row['per_iteration']-(empty if case!='empty' else 0)
                if case=='nop': row['dispatch_per_opcode']=row['net']/8
            results[f'{dispatch}-{registers}']=rows
            (a.work/'dispatch.json').write_text(json.dumps({'iterations':a.iterations,'repetitions':a.repetitions,'cpu':a.cpu,'rows':results},indent=2)+'\n')
if __name__=='__main__':main()
